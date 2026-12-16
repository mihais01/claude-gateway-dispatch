//! Windows UI Automation helper for Claude Remote Control (`crc-uia`).
//!
//! Step 3 scope: safely submit a prompt into the *currently active* Claude
//! Desktop Code session after verifying its project and title against the
//! backend's target session. This helper never selects a different session as a
//! fallback and never overwrites a non-empty local composer draft.
//!
//! Protocol: backend invokes `crc-uia submit-prompt --session-id ... --project
//! ... --session-title ...` with the prompt on stdin. The helper prints a single
//! JSON object: {"status":"submitted"|"uncertain"|"failed","detail":"..."}.

use serde_json::{json, Value};
use std::io::Read;
use std::thread;
use std::time::{Duration, Instant};
use windows::core::BSTR;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement,
    IUIAutomationInvokePattern, IUIAutomationValuePattern, TreeScope_Children,
    TreeScope_Descendants, UIA_ButtonControlTypeId, UIA_ControlTypePropertyId,
    UIA_EditControlTypeId, UIA_InvokePatternId, UIA_NamePropertyId, UIA_ValuePatternId,
    UIA_WindowControlTypeId,
};

const COMPOSER_NAME: &str = "Prompt";
const SEND_BUTTON_NAME: &str = "Send";
const TITLE_SUFFIX: &str = ", rename session";
const FOLDER_PREFIX: &str = "Folder: ";
const SETTLE_TIMEOUT: Duration = Duration::from_secs(5);

struct ActiveView {
    window: IUIAutomationElement,
    title: String,
    folder: Option<String>,
    composer_value: IUIAutomationValuePattern,
}

fn bstr_to_string(value: BSTR) -> String {
    String::try_from(value).unwrap_or_default()
}

fn bool_value(value: windows::core::BOOL) -> bool {
    value.as_bool()
}

fn normalize_text(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

struct Ui {
    automation: IUIAutomation,
}

impl Ui {
    fn new() -> Result<Self, String> {
        // SAFETY: CoInitializeEx initializes COM for this single-threaded CLI
        // process; RPC_E_CHANGED_MODE means COM was already initialized and is
        // acceptable. CoCreateInstance creates the in-process UIAutomation
        // object; all calls happen on the same thread for this process lifetime.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("failed to create UIAutomation object: {e}"))?;
            Ok(Self { automation })
        }
    }

    fn control_type_condition(
        &self,
        control_type: windows::Win32::UI::Accessibility::UIA_CONTROLTYPE_ID,
    ) -> Result<IUIAutomationCondition, String> {
        // SAFETY: Creates a property condition for the UIA control type property;
        // the VARIANT is owned for the duration of the call.
        unsafe {
            self.automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(control_type.0))
                .map_err(|e| format!("failed to create control type condition: {e}"))
        }
    }

    fn prompt_edit_condition(&self) -> Result<IUIAutomationCondition, String> {
        let edit = self.control_type_condition(UIA_EditControlTypeId)?;
        // SAFETY: Creates a property condition for the exact accessible name
        // "Prompt"; the VARIANT lives until CreatePropertyCondition returns.
        let name = unsafe {
            self.automation
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from(COMPOSER_NAME))
                .map_err(|e| format!("failed to create composer name condition: {e}"))?
        };
        // SAFETY: Combines two valid conditions; both interfaces stay alive for
        // the duration of the call.
        unsafe {
            self.automation
                .CreateAndCondition(&edit, &name)
                .map_err(|e| format!("failed to create composer condition: {e}"))
        }
    }

    fn find_active_view(&self) -> Result<ActiveView, String> {
        // SAFETY: GetRootElement returns the UIA desktop root element.
        let root = unsafe {
            self.automation
                .GetRootElement()
                .map_err(|e| format!("failed to get UIA root: {e}"))?
        };
        let window_cond = self.control_type_condition(UIA_WindowControlTypeId)?;
        // SAFETY: FindAll with a valid condition returns matching top-level windows.
        let windows = unsafe {
            root.FindAll(TreeScope_Children, &window_cond)
                .map_err(|e| format!("failed to enumerate top-level windows: {e}"))?
        };
        // SAFETY: Length/GetElement are valid on the returned element array.
        let count = unsafe {
            windows
                .Length()
                .map_err(|e| format!("window query failed: {e}"))?
        };
        let mut last_error: Option<String> = None;
        for index in 0..count {
            // SAFETY: index is within [0, count) from Length above.
            let window = match unsafe { windows.GetElement(index) } {
                Ok(element) => element,
                Err(_) => continue,
            };
            // SAFETY: CurrentName reads the cached current accessible name.
            let name = bstr_to_string(unsafe { window.CurrentName().unwrap_or_default() });
            if name != "Claude" {
                continue;
            }
            match self.inspect_window(window) {
                Ok(view) => return Ok(view),
                Err(error) => last_error = Some(error),
            }
        }
        Err(last_error.unwrap_or_else(|| {
            "Claude Desktop window not found (is the Desktop app running?)".to_string()
        }))
    }

    fn inspect_window(&self, window: IUIAutomationElement) -> Result<ActiveView, String> {
        // SAFETY: Reads current properties of an existing UIA element.
        let offscreen = unsafe { window.CurrentIsOffscreen().map(bool_value).unwrap_or(false) };
        if offscreen {
            return Err("Claude Desktop window is minimized or not visible".to_string());
        }
        let button_cond = self.control_type_condition(UIA_ButtonControlTypeId)?;
        // SAFETY: FindAll traverses descendants with a valid button condition.
        let buttons = unsafe {
            window
                .FindAll(TreeScope_Descendants, &button_cond)
                .map_err(|e| format!("failed to enumerate buttons: {e}"))?
        };
        // SAFETY: Length/GetElement valid on the returned array.
        let button_count = unsafe {
            buttons
                .Length()
                .map_err(|e| format!("button query failed: {e}"))?
        };
        let mut title: Option<String> = None;
        let mut folder: Option<String> = None;
        for index in 0..button_count {
            // SAFETY: index is within array bounds.
            let Ok(button) = (unsafe { buttons.GetElement(index) }) else {
                continue;
            };
            // SAFETY: CurrentName reads the element name.
            let name = bstr_to_string(unsafe { button.CurrentName().unwrap_or_default() });
            if title.is_none() {
                if let Some(value) = name.strip_suffix(TITLE_SUFFIX) {
                    title = Some(value.trim().to_string());
                    continue;
                }
            }
            if folder.is_none() {
                if let Some(value) = name.strip_prefix(FOLDER_PREFIX) {
                    folder = Some(value.trim().to_string());
                }
            }
        }
        let title = title.ok_or_else(|| {
            "active Claude Desktop session header not found; a Code session may not be open"
                .to_string()
        })?;

        let edit_cond = self.prompt_edit_condition()?;
        // SAFETY: FindFirst with a valid condition returns the composer or null.
        let edit = unsafe {
            window
                .FindFirst(TreeScope_Descendants, &edit_cond)
                .map_err(|e| format!("prompt composer not found: {e}"))?
        };
        // SAFETY: Reads current enabled/offscreen state of the composer.
        let (enabled, edit_offscreen) = unsafe {
            (
                edit.CurrentIsEnabled().map(bool_value).unwrap_or(false),
                edit.CurrentIsOffscreen().map(bool_value).unwrap_or(true),
            )
        };
        if !enabled || edit_offscreen {
            return Err(
                "prompt composer is not available in the foreground Claude Desktop window"
                    .to_string(),
            );
        }
        // SAFETY: GetCurrentPatternAs obtains the ValuePattern interface when supported.
        let composer_value: IUIAutomationValuePattern = unsafe {
            edit.GetCurrentPatternAs(UIA_ValuePatternId)
                .map_err(|e| format!("prompt composer does not support ValuePattern: {e}"))?
        };
        Ok(ActiveView {
            window,
            title,
            folder,
            composer_value,
        })
    }

    fn find_send_button(&self, view: &ActiveView) -> Result<IUIAutomationElement, String> {
        let button_cond = self.control_type_condition(UIA_ButtonControlTypeId)?;
        // SAFETY: FindAll traverses the active window descendants.
        let buttons = unsafe {
            view.window
                .FindAll(TreeScope_Descendants, &button_cond)
                .map_err(|e| format!("failed to enumerate buttons: {e}"))?
        };
        // SAFETY: Length/GetElement valid on the returned array.
        let count = unsafe {
            buttons
                .Length()
                .map_err(|e| format!("button query failed: {e}"))?
        };
        let mut matching: Vec<IUIAutomationElement> = Vec::new();
        for index in 0..count {
            // SAFETY: index is within bounds.
            let Ok(button) = (unsafe { buttons.GetElement(index) }) else {
                continue;
            };
            // SAFETY: Reads current accessible name and state.
            let name = bstr_to_string(unsafe { button.CurrentName().unwrap_or_default() });
            if name != SEND_BUTTON_NAME {
                continue;
            }
            let enabled = unsafe { button.CurrentIsEnabled().map(bool_value).unwrap_or(false) };
            let offscreen = unsafe { button.CurrentIsOffscreen().map(bool_value).unwrap_or(true) };
            if enabled && !offscreen {
                matching.push(button);
            }
        }
        match matching.len() {
            0 => Err("enabled Send button not found in the active session".to_string()),
            1 => Ok(matching.remove(0)),
            _ => Err("multiple Send buttons found; refusing to guess".to_string()),
        }
    }

    fn set_composer_value(&self, view: &ActiveView, value: &str) -> Result<(), String> {
        // SAFETY: ValuePattern.SetValue writes the accessible value of the composer.
        unsafe {
            view.composer_value
                .SetValue(&BSTR::from(value))
                .map_err(|e| format!("failed to set composer value: {e}"))
        }
    }

    fn composer_value(&self, view: &ActiveView) -> String {
        // SAFETY: CurrentValue reads the composer's current value.
        unsafe {
            view.composer_value
                .CurrentValue()
                .map(bstr_to_string)
                .unwrap_or_default()
        }
    }

    fn invoke_button(&self, button: &IUIAutomationElement) -> Result<(), String> {
        // SAFETY: GetCurrentPatternAs obtains InvokePattern; Invoke triggers the
        // button's accessible action on the UI element.
        unsafe {
            let invoke: IUIAutomationInvokePattern = button
                .GetCurrentPatternAs(UIA_InvokePatternId)
                .map_err(|e| format!("Send button does not support InvokePattern: {e}"))?;
            invoke
                .Invoke()
                .map_err(|e| format!("failed to invoke Send: {e}"))
        }
    }
}

fn print_result(status: &str, detail: &str) {
    println!("{}", json!({ "status": status, "detail": detail }));
}

fn run_inspect() -> (String, i32) {
    let ui = match Ui::new() {
        Ok(ui) => ui,
        Err(error) => return (error, 1),
    };
    match ui.find_active_view() {
        Ok(view) => {
            let value = ui.composer_value(&view);
            let payload = json!({
                "status": "ok",
                "active_title": view.title,
                "folder": view.folder,
                "composer_empty": value.trim().is_empty(),
                "composer_value_length": value.chars().count(),
            });
            (payload.to_string(), 0)
        }
        Err(error) => (error, 1),
    }
}

struct SubmitArgs {
    session_id: String,
    project: String,
    session_title: String,
}

fn submit_prompt(args: SubmitArgs, prompt: &str) -> (Value, i32) {
    if prompt.trim().is_empty() {
        return (json!({"status": "failed", "detail": "empty prompt"}), 1);
    }
    let ui = match Ui::new() {
        Ok(ui) => ui,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };
    let view = match ui.find_active_view() {
        Ok(view) => view,
        Err(error) => return (json!({"status": "failed", "detail": error}), 1),
    };

    // Fail closed unless the active session matches the requested target.
    if normalize_text(&view.title) != normalize_text(&args.session_title) {
        return (
            json!({
                "status": "failed",
                "detail": "active Claude Desktop session title does not match target session; refusing to submit",
                "session_id": args.session_id,
            }),
            1,
        );
    }
    let folder_matches = view
        .folder
        .as_deref()
        .is_some_and(|folder| folder.eq_ignore_ascii_case(&args.project));
    if !folder_matches {
        return (
            json!({
                "status": "failed",
                "detail": "active Claude Desktop project folder does not match target project; refusing to submit",
                "session_id": args.session_id,
            }),
            1,
        );
    }

    let existing = ui.composer_value(&view);
    if !existing.trim().is_empty() {
        return (
            json!({
                "status": "failed",
                "detail": "composer already contains an unsent local draft; refusing to overwrite",
                "session_id": args.session_id,
            }),
            1,
        );
    }

    if let Err(error) = ui.set_composer_value(&view, prompt) {
        return (json!({"status": "failed", "detail": error}), 1);
    }
    thread::sleep(Duration::from_millis(180));
    let readback = ui.composer_value(&view);
    if readback != prompt && readback.trim_end() != prompt.trim_end() {
        // Restore the empty composer since we know it was empty before.
        let _ = ui.set_composer_value(&view, "");
        return (
            json!({
                "status": "failed",
                "detail": "prompt text verification failed after setting composer value",
            }),
            1,
        );
    }

    let send_button = match ui.find_send_button(&view) {
        Ok(button) => button,
        Err(error) => {
            let _ = ui.set_composer_value(&view, "");
            return (json!({"status": "failed", "detail": error}), 1);
        }
    };
    if let Err(error) = ui.invoke_button(&send_button) {
        let _ = ui.set_composer_value(&view, "");
        return (json!({"status": "failed", "detail": error}), 1);
    }

    let start = Instant::now();
    loop {
        thread::sleep(Duration::from_millis(120));
        if ui.composer_value(&view).trim().is_empty() {
            return (
                json!({
                    "status": "submitted",
                    "detail": "prompt submitted into active Claude Desktop session",
                    "session_id": args.session_id,
                }),
                0,
            );
        }
        if start.elapsed() >= SETTLE_TIMEOUT {
            return (
                json!({
                    "status": "uncertain",
                    "detail": "Send was invoked but the composer did not clear before timeout",
                    "session_id": args.session_id,
                }),
                0,
            );
        }
    }
}

fn parse_submit_args(args: &[String]) -> Result<SubmitArgs, String> {
    let mut session_id = None;
    let mut project = None;
    let mut session_title = None;
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("missing value for {flag}"))?
            .clone();
        match flag {
            "--session-id" => session_id = Some(value),
            "--project" => project = Some(value),
            "--session-title" => session_title = Some(value),
            _ => return Err(format!("unknown argument: {flag}")),
        }
        index += 2;
    }
    Ok(SubmitArgs {
        session_id: session_id.ok_or("missing --session-id")?,
        project: project.ok_or("missing --project")?,
        session_title: session_title.ok_or("missing --session-title")?,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = args.first().map(String::as_str) else {
        eprintln!("usage: crc-uia submit-prompt --session-id <id> --project <name> --session-title <title>");
        eprintln!("       crc-uia inspect");
        std::process::exit(2);
    };
    match command {
        "inspect" => {
            let (text, code) = run_inspect();
            if code == 0 {
                println!("{text}");
            } else {
                println!("{}", json!({"status": "failed", "detail": text}));
            }
            std::process::exit(code);
        }
        "submit-prompt" => {
            let submit_args = match parse_submit_args(&args[1..]) {
                Ok(parsed) => parsed,
                Err(error) => {
                    print_result("failed", &error);
                    std::process::exit(2);
                }
            };
            let mut prompt = String::new();
            if std::io::stdin().read_to_string(&mut prompt).is_err() {
                print_result("failed", "failed to read prompt from stdin");
                std::process::exit(1);
            }
            let (payload, code) = submit_prompt(submit_args, &prompt);
            println!("{payload}");
            std::process::exit(code);
        }
        other => {
            print_result("failed", &format!("unknown command: {other}"));
            std::process::exit(2);
        }
    }
}
