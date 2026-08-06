use std::collections::HashSet;
use std::io::{self, Write};
use std::ptr::{self, NonNull};
use std::thread;
use std::time::Duration;

use objc2::rc::autoreleasepool;
use objc2_app_kit::{NSRunningApplication, NSWorkspace};
use objc2_application_services::{
    AXError, AXIsProcessTrustedWithOptions, AXUIElement, kAXTrustedCheckOptionPrompt,
};
use objc2_core_foundation::{
    CFArray, CFAttributedString, CFBoolean, CFDictionary, CFNumber, CFRetained, CFString, CFType,
};
use objc2_core_graphics::{
    CGWindowListCopyWindowInfo, CGWindowListOption, kCGNullWindowID, kCGWindowLayer,
    kCGWindowOwnerPID,
};
use serde::Serialize;

const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(200);
const MAX_ANCESTOR_DEPTH: usize = 5;

const AX_FOCUSED_UI_ELEMENT: &str = "AXFocusedUIElement";
const AX_ENHANCED_USER_INTERFACE: &str = "AXEnhancedUserInterface";
const AX_MANUAL_ACCESSIBILITY: &str = "AXManualAccessibility";
const AX_PARENT: &str = "AXParent";
const AX_ROLE: &str = "AXRole";
const AX_SUBROLE: &str = "AXSubrole";
const AX_VALUE: &str = "AXValue";

const AX_COMBO_BOX: &str = "AXComboBox";
const AX_SECURE_TEXT_FIELD: &str = "AXSecureTextField";
const AX_TEXT_AREA: &str = "AXTextArea";
const AX_TEXT_FIELD: &str = "AXTextField";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct TextSnapshot {
    pid: libc::pid_t,
    application: String,
    role: String,
    text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FocusDiagnostic {
    pid: libc::pid_t,
    application: String,
    role: String,
    subrole: String,
    reason: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum FocusState {
    Text(TextSnapshot),
    Unavailable(FocusDiagnostic),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FrontmostApplication {
    pid: libc::pid_t,
    name: String,
    bundle_id: String,
}

pub fn run() -> Result<(), String> {
    if !request_accessibility_permission() {
        return Err(
            "Accessibility permission is required. Approve the prompt in System Settings > \
             Privacy & Security > Accessibility, then run grammy again."
                .to_owned(),
        );
    }

    let output_host_bundle_id = std::env::var("__CFBundleIdentifier")
        .ok()
        .filter(|bundle_id| !bundle_id.is_empty());
    eprintln!(
        "Watching focused text outside the console host {}. Switch applications and type; press Ctrl-C to stop.",
        output_host_bundle_id.as_deref().unwrap_or("<unknown>")
    );

    let mut configured_processes = HashSet::new();
    let mut previous_state = None;
    let mut previous_error = None;
    let mut previous_configuration_error = None;
    let mut host_was_frontmost = false;
    let mut previous_frontmost = None;

    loop {
        let Some(frontmost) = frontmost_application() else {
            eprintln!("[grammy] macOS did not report a frontmost application; retrying");
            thread::sleep(DEFAULT_POLL_INTERVAL);
            continue;
        };

        if previous_frontmost.as_ref() != Some(&frontmost) {
            eprintln!(
                "[grammy] detected frontmost app {} (pid={})",
                frontmost.name, frontmost.pid
            );
            previous_frontmost = Some(frontmost.clone());
        }

        if output_host_bundle_id.as_deref() == Some(frontmost.bundle_id.as_str()) {
            if !host_was_frontmost {
                eprintln!(
                    "[grammy] ignoring host app {} to prevent a console-output feedback loop",
                    frontmost.name
                );
            }
            host_was_frontmost = true;
            previous_state = None;
            thread::sleep(DEFAULT_POLL_INTERVAL);
            continue;
        }
        host_was_frontmost = false;

        // SAFETY: The PID comes from NSRunningApplication and the returned
        // Core Foundation object is owned by CFRetained.
        let application = unsafe { AXUIElement::new_application(frontmost.pid) };

        match configure_application(&application, frontmost.pid, &mut configured_processes) {
            Ok(()) => previous_configuration_error = None,
            Err(error) if is_transient(error) => {
                if previous_configuration_error != Some((frontmost.pid, error)) {
                    eprintln!(
                        "[grammy] {} (pid={}) compatibility setup will retry: {}",
                        frontmost.name,
                        frontmost.pid,
                        describe_error(error)
                    );
                }
                previous_configuration_error = Some((frontmost.pid, error));
            }
            Err(error) => {
                return Err(format!(
                    "{} compatibility setup failed: {}",
                    frontmost.name,
                    describe_error(error)
                ));
            }
        }

        match focused_state(&application, &frontmost) {
            Ok(current) => {
                previous_error = None;
                if previous_state.as_ref() != Some(&current) {
                    match &current {
                        FocusState::Text(snapshot) => emit_snapshot(snapshot)?,
                        FocusState::Unavailable(diagnostic) => eprintln!(
                            "[grammy] focused app={} pid={} role={} subrole={}; {}",
                            diagnostic.application,
                            diagnostic.pid,
                            display_or_unknown(&diagnostic.role),
                            display_or_unknown(&diagnostic.subrole),
                            diagnostic.reason
                        ),
                    }
                }
                previous_state = Some(current);
            }
            Err(error) if is_transient(error) => {
                if previous_error != Some((frontmost.pid, error)) {
                    eprintln!(
                        "[grammy] {} (pid={}) is temporarily unreadable: {}",
                        frontmost.name,
                        frontmost.pid,
                        describe_error(error)
                    );
                }
                previous_error = Some((frontmost.pid, error));
                previous_state = None;
            }
            Err(error) => return Err(format!("Accessibility API failed with {error:?}")),
        }

        thread::sleep(DEFAULT_POLL_INTERVAL);
    }
}

fn frontmost_application() -> Option<FrontmostApplication> {
    frontmost_window_application().or_else(workspace_frontmost_application)
}

fn workspace_frontmost_application() -> Option<FrontmostApplication> {
    autoreleasepool(|_| {
        let application = NSWorkspace::sharedWorkspace().frontmostApplication()?;
        running_application(application.processIdentifier())
    })
}

fn frontmost_window_application() -> Option<FrontmostApplication> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let windows = CGWindowListCopyWindowInfo(options, kCGNullWindowID)?;

    // Core Graphics documents each member of this array as a dictionary whose
    // keys are CFStrings and whose values are arbitrary Core Foundation types.
    let windows =
        unsafe { CFRetained::cast_unchecked::<CFArray<CFDictionary<CFString, CFType>>>(windows) };

    for window in windows.iter() {
        let Some(layer) = unsafe { window.get_unchecked(kCGWindowLayer) }
            .and_then(|value| value.downcast_ref::<CFNumber>())
            .and_then(CFNumber::as_i32)
        else {
            continue;
        };
        if layer != 0 {
            continue;
        }

        let Some(pid) = unsafe { window.get_unchecked(kCGWindowOwnerPID) }
            .and_then(|value| value.downcast_ref::<CFNumber>())
            .and_then(CFNumber::as_i32)
        else {
            continue;
        };
        if pid > 0 {
            return running_application(pid);
        }
    }

    None
}

fn running_application(pid: libc::pid_t) -> Option<FrontmostApplication> {
    if pid <= 0 {
        return None;
    }

    autoreleasepool(|_| {
        let application = NSRunningApplication::runningApplicationWithProcessIdentifier(pid)?;
        let name = application
            .localizedName()
            .map(|name| name.to_string())
            .unwrap_or_else(|| "<unknown>".to_owned());
        let bundle_id = application
            .bundleIdentifier()
            .map(|bundle_id| bundle_id.to_string())
            .unwrap_or_default();
        Some(FrontmostApplication {
            pid,
            name,
            bundle_id,
        })
    })
}

fn emit_snapshot(snapshot: &TextSnapshot) -> Result<(), String> {
    // JSON Lines is deliberate: the next stage can debounce this stream and
    // submit the latest snapshot to an LLM without parsing prose.
    let json = serde_json::to_string(snapshot).map_err(|error| error.to_string())?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "{json}").map_err(|error| error.to_string())?;
    stdout.flush().map_err(|error| error.to_string())
}

fn display_or_unknown(value: &str) -> &str {
    if value.is_empty() { "<unknown>" } else { value }
}

fn request_accessibility_permission() -> bool {
    // AXIsProcessTrustedWithOptions does not block for the user's response. A first
    // run normally opens the macOS prompt and exits; the user then launches again.
    let key: &CFType = unsafe { kAXTrustedCheckOptionPrompt }.as_ref();
    let prompt: &CFType = CFBoolean::new(true).as_ref();
    let options = CFDictionary::<CFType, CFType>::from_slices(&[key], &[prompt]);
    let options: &CFDictionary = (*options).as_ref();

    // SAFETY: The dictionary contains the documented CFString -> CFBoolean pair.
    unsafe { AXIsProcessTrustedWithOptions(Some(options)) }
}

fn configure_application(
    application: &AXUIElement,
    pid: libc::pid_t,
    configured_processes: &mut HashSet<libc::pid_t>,
) -> Result<(), AXError> {
    if configured_processes.contains(&pid) {
        return Ok(());
    }

    // Chromium enables its native accessibility mode when assistive software
    // asks for the application role.
    let _ = copy_string_attribute(application, AX_ROLE)?;

    let enabled: &CFType = CFBoolean::new(true).as_ref();
    let manual = set_boolean_attribute(application, AX_MANUAL_ACCESSIBILITY, enabled);
    let enhanced = set_boolean_attribute(application, AX_ENHANCED_USER_INTERFACE, enabled);

    for result in [manual, enhanced] {
        match result {
            AXError::Success
            | AXError::AttributeUnsupported
            | AXError::NoValue
            | AXError::IllegalArgument
            | AXError::NotImplemented => {}
            AXError::CannotComplete | AXError::InvalidUIElement | AXError::APIDisabled => {
                return Err(result);
            }
            // Compatibility attributes are optional and vary by framework.
            // The real focused-element query below remains authoritative.
            _ => {}
        }
    }

    configured_processes.insert(pid);
    if manual == AXError::Success || enhanced == AXError::Success {
        eprintln!("[grammy] requested web accessibility compatibility for pid={pid}");
    }
    Ok(())
}

fn set_boolean_attribute(application: &AXUIElement, attribute: &str, value: &CFType) -> AXError {
    let attribute = CFString::from_str(attribute);
    // SAFETY: The application element, attribute, and CFBoolean remain valid
    // for the duration of the call.
    unsafe { application.set_attribute_value(&attribute, value) }
}

fn focused_state(
    application: &AXUIElement,
    frontmost: &FrontmostApplication,
) -> Result<FocusState, AXError> {
    let Some(focused) = copy_attribute(application, AX_FOCUSED_UI_ELEMENT)?
        .and_then(|value| value.downcast::<AXUIElement>().ok())
    else {
        return Ok(FocusState::Unavailable(FocusDiagnostic {
            pid: frontmost.pid,
            application: frontmost.name.clone(),
            role: String::new(),
            subrole: String::new(),
            reason: "the application did not expose AXFocusedUIElement",
        }));
    };

    let focused_pid = element_pid(&focused)?;
    let focused_role = copy_string_attribute(&focused, AX_ROLE)?.unwrap_or_default();
    let focused_subrole = copy_string_attribute(&focused, AX_SUBROLE)?.unwrap_or_default();
    let mut candidate = focused;

    for _ in 0..=MAX_ANCESTOR_DEPTH {
        let role = copy_string_attribute(&candidate, AX_ROLE)?.unwrap_or_default();
        let subrole = copy_string_attribute(&candidate, AX_SUBROLE)?.unwrap_or_default();

        if subrole == AX_SECURE_TEXT_FIELD {
            return Ok(FocusState::Unavailable(FocusDiagnostic {
                pid: focused_pid,
                application: frontmost.name.clone(),
                role: focused_role,
                subrole: focused_subrole,
                reason: "secure text fields are intentionally ignored",
            }));
        }

        let is_editor_role = matches!(role.as_str(), AX_TEXT_FIELD | AX_TEXT_AREA | AX_COMBO_BOX);
        if (is_editor_role || is_attribute_settable(&candidate, AX_VALUE)?)
            && let Some(text) = copy_text_attribute(&candidate, AX_VALUE)?
        {
            return Ok(FocusState::Text(TextSnapshot {
                pid: focused_pid,
                application: frontmost.name.clone(),
                role,
                text,
            }));
        }

        let Some(parent) = copy_attribute(&candidate, AX_PARENT)?
            .and_then(|value| value.downcast::<AXUIElement>().ok())
        else {
            break;
        };
        candidate = parent;
    }

    Ok(FocusState::Unavailable(FocusDiagnostic {
        pid: focused_pid,
        application: frontmost.name.clone(),
        role: focused_role,
        subrole: focused_subrole,
        reason: "no string AXValue was exposed on the focused element or its ancestors",
    }))
}

fn is_attribute_settable(element: &AXUIElement, attribute: &str) -> Result<bool, AXError> {
    let attribute = CFString::from_str(attribute);
    let mut settable = 0_u8;
    // SAFETY: `settable` is a valid writable Darwin Boolean out-parameter.
    let error = unsafe { element.is_attribute_settable(&attribute, NonNull::from(&mut settable)) };
    match error {
        AXError::Success => Ok(settable != 0),
        AXError::AttributeUnsupported | AXError::NoValue => Ok(false),
        other => Err(other),
    }
}

fn describe_error(error: AXError) -> &'static str {
    match error {
        AXError::CannotComplete => "AXErrorCannotComplete (-25204): target app did not answer",
        AXError::APIDisabled => "AXErrorAPIDisabled (-25211): Accessibility access is disabled",
        AXError::InvalidUIElement => "AXErrorInvalidUIElement (-25202)",
        AXError::AttributeUnsupported => "AXErrorAttributeUnsupported (-25205)",
        AXError::NoValue => "AXErrorNoValue (-25212)",
        AXError::NotImplemented => "AXErrorNotImplemented (-25208)",
        _ => "unknown Accessibility error",
    }
}

fn element_pid(element: &AXUIElement) -> Result<libc::pid_t, AXError> {
    let mut pid = 0;
    // SAFETY: `pid` points to writable memory for the duration of the call.
    let error = unsafe { element.pid(NonNull::from(&mut pid)) };
    if error != AXError::Success {
        return Err(error);
    }
    Ok(pid)
}

fn copy_string_attribute(
    element: &AXUIElement,
    attribute: &str,
) -> Result<Option<String>, AXError> {
    Ok(copy_attribute(element, attribute)?
        .and_then(|value| value.downcast::<CFString>().ok())
        .map(|value| value.to_string()))
}

fn copy_text_attribute(element: &AXUIElement, attribute: &str) -> Result<Option<String>, AXError> {
    let Some(value) = copy_attribute(element, attribute)? else {
        return Ok(None);
    };

    let value = match value.downcast::<CFString>() {
        Ok(value) => return Ok(Some(value.to_string())),
        Err(value) => value,
    };

    Ok(value
        .downcast::<CFAttributedString>()
        .ok()
        .and_then(|value| value.string().map(|string| string.to_string())))
}

fn copy_attribute(
    element: &AXUIElement,
    attribute: &str,
) -> Result<Option<CFRetained<CFType>>, AXError> {
    let attribute = CFString::from_str(attribute);
    let mut raw_value: *const CFType = ptr::null();

    // SAFETY: `raw_value` is a valid out-pointer. On success, Copy semantics
    // return a +1 retained Core Foundation object which CFRetained takes over.
    let error = unsafe { element.copy_attribute_value(&attribute, NonNull::from(&mut raw_value)) };

    match error {
        AXError::Success => {
            let Some(raw_value) = NonNull::new(raw_value.cast_mut()) else {
                return Ok(None);
            };
            // SAFETY: Successful AX Copy calls return ownership at +1.
            Ok(Some(unsafe { CFRetained::from_raw(raw_value) }))
        }
        AXError::NoValue | AXError::AttributeUnsupported => Ok(None),
        other => Err(other),
    }
}

fn is_transient(error: AXError) -> bool {
    matches!(
        error,
        AXError::CannotComplete
            | AXError::InvalidUIElement
            | AXError::NoValue
            | AXError::AttributeUnsupported
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(text: &str) -> TextSnapshot {
        TextSnapshot {
            pid: 42,
            application: "Test App".to_owned(),
            role: "AXTextArea".to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn diagnostic_display_marks_missing_values() {
        assert_eq!(display_or_unknown(""), "<unknown>");
        assert_eq!(display_or_unknown("AXTextArea"), "AXTextArea");
    }

    #[test]
    fn accessibility_errors_have_readable_descriptions() {
        assert!(describe_error(AXError::CannotComplete).contains("-25204"));
        assert!(describe_error(AXError::APIDisabled).contains("disabled"));
    }

    #[test]
    fn snapshots_compare_by_text() {
        let before = snapshot("first");
        let after = snapshot("second");

        assert_eq!(before, before.clone());
        assert_ne!(before, after);
    }

    #[test]
    fn editor_roles_cover_native_and_web_text_controls() {
        assert!(matches!(AX_TEXT_FIELD, "AXTextField"));
        assert!(matches!(AX_TEXT_AREA, "AXTextArea"));
        assert!(matches!(AX_COMBO_BOX, "AXComboBox"));
    }
}
