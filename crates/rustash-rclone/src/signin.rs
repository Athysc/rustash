//! Non-interactive iCloud sign-in over rclone's `config/create` /
//! `config/update` state machine (plan §9.4 step 3).
//!
//! rclone's `iclouddrive` backend asks its questions one at a time; Rustash
//! shows each in its own UI (GUI dialog or CLI prompt) and feeds the answer
//! back with `continue` + `state` + `result`:
//!
//! 1. Apple ID + password ⇒ Apple pushes a code to the trusted devices;
//! 2. the 6-digit code (or `sms`, then a phone choice, then the SMS code);
//! 3. rclone stores session cookies + trust token in the encrypted config.
//!
//! Sign-in is only reported as successful after **iCloud Drive itself
//! answers** (a root listing): with "Access iCloud Data on the Web" off,
//! the 2FA step succeeds and only the first Drive call fails (spike lesson).
//!
//! Rustash never logs or stores the Apple ID password itself; rclone keeps
//! it obscured inside its encrypted config, which re-verification reuses.

use crate::problems::{Problem, classify};
use crate::rc::{Rc, RcError, field, str_field};
use serde::Serialize;
use serde_json::{Value, json};

/// Name of the remote in the private config.
pub const REMOTE: &str = "icloud";

/// What rclone asks next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Step {
    /// A verification code: from a trusted device (`sms: false`; answering
    /// `sms` switches to a text message) or sent by SMS.
    Code {
        sms: bool,
        prompt: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Pick the phone number for the SMS code.
    ChoosePhone {
        options: Vec<PhoneOption>,
        prompt: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// A question this version does not know; answered as free text.
    Question {
        prompt: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Signed in, and iCloud Drive answered.
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PhoneOption {
    /// Value to answer with (rclone's `<id>_<mode>`).
    pub value: String,
    /// Masked number, e.g. `+1 (•••) •••-••12`.
    pub label: String,
}

/// Why sign-in stopped.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignInError {
    /// A known iCloud problem with plain-language help.
    #[error("{}", .0.summary())]
    Problem(Problem, String),
    /// Anything else rclone reported.
    #[error("{0}")]
    Other(String),
    /// The sidecar could not be used.
    #[error("{0}")]
    Sidecar(String),
}

impl SignInError {
    pub fn problem(&self) -> Option<Problem> {
        match self {
            Self::Problem(p, _) => Some(*p),
            _ => None,
        }
    }

    /// rclone's raw message, for logs (never contains secrets: rclone does
    /// not echo passwords or codes).
    pub fn detail(&self) -> &str {
        match self {
            Self::Problem(_, d) | Self::Other(d) | Self::Sidecar(d) => d,
        }
    }

    /// Message for the UI: summary plus help.
    pub fn explain(&self) -> String {
        match self {
            Self::Problem(p, _) => p.help().to_owned(),
            Self::Other(m) => format!("iCloud sign-in failed: {m}"),
            Self::Sidecar(m) => m.clone(),
        }
    }
}

impl From<RcError> for SignInError {
    fn from(e: RcError) -> Self {
        match e {
            RcError::Failed { message, .. } => match classify(&message) {
                Some(p) => Self::Problem(p, message),
                None => Self::Other(message),
            },
            other => Self::Sidecar(other.to_string()),
        }
    }
}

/// An unfinished sign-in: rclone's opaque state between questions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    state: String,
    pub step: Step,
}

/// Outcome of one round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Progress {
    /// Another question.
    Ask(Pending),
    /// rclone has a session; iCloud Drive has not been checked yet.
    SessionSaved,
}

/// Map rclone's `config/*` answer to the next step.
fn next(out: &Value) -> Progress {
    let state = str_field(out, "State");
    if state.is_empty() {
        return Progress::SessionSaved;
    }
    let error = Some(str_field(out, "Error")).filter(|e| !e.is_empty());
    let opt = field(out, "Option");
    let name = str_field(opt, "Name");
    let prompt = str_field(opt, "Help");
    let examples: Vec<PhoneOption> = field(opt, "Examples")
        .as_array()
        .map(|a| {
            a.iter()
                .map(|e| PhoneOption {
                    value: str_field(e, "Value"),
                    label: str_field(e, "Help"),
                })
                .collect()
        })
        .unwrap_or_default();
    let step = match name.as_str() {
        "config_2fa" => Step::Code {
            sms: false,
            prompt,
            error,
        },
        "config_2fa_sms" => Step::Code {
            sms: true,
            prompt,
            error,
        },
        _ if !examples.is_empty() => Step::ChoosePhone {
            options: examples,
            prompt,
            error,
        },
        _ => Step::Question { prompt, error },
    };
    Progress::Ask(Pending { state, step })
}

fn forget_remote(rc: &dyn Rc) {
    let _ = rc.call("config/delete", json!({ "name": REMOTE }));
}

/// Whether the private config holds an iCloud remote.
pub fn has_remote(rc: &dyn Rc) -> Result<bool, RcError> {
    let out = rc.call("config/listremotes", json!({}))?;
    Ok(out
        .get("remotes")
        .and_then(Value::as_array)
        .is_some_and(|r| r.iter().any(|v| v.as_str() == Some(REMOTE))))
}

/// First step: Apple ID + password. Replaces any saved session. Callers
/// clear rclone's cache first (fresh sidecar, [`crate::PrivateDir::clear_cache`]).
pub fn start(rc: &dyn Rc, apple_id: &str, password: &str) -> Result<Progress, SignInError> {
    let apple_id = apple_id.trim();
    if apple_id.is_empty() || password.is_empty() {
        return Err(SignInError::Problem(
            Problem::WrongPassword,
            "Apple ID and password are required".into(),
        ));
    }
    let res = rc.call(
        "config/create",
        json!({
            "name": REMOTE,
            "type": "iclouddrive",
            "parameters": { "apple_id": apple_id, "password": password },
            "opt": { "nonInteractive": true, "obscure": true },
        }),
    );
    match res {
        Ok(out) => Ok(next(&out)),
        Err(e) => {
            forget_remote(rc);
            Err(e.into())
        }
    }
}

/// Re-verify with the saved Apple ID and password: Apple sends a new code.
/// Fails with [`Problem::WrongPassword`] / [`Problem::NotSignedIn`] if the
/// saved credentials are gone or no longer valid (ask for them again).
pub fn reverify(rc: &dyn Rc) -> Result<Progress, SignInError> {
    if !has_remote(rc)? {
        return Err(SignInError::Problem(
            Problem::NotSignedIn,
            "no saved iCloud session".into(),
        ));
    }
    let out = rc.call(
        "config/update",
        json!({ "name": REMOTE, "parameters": {}, "opt": { "nonInteractive": true } }),
    )?;
    Ok(next(&out))
}

/// Answer the pending question (`answer` is the code, `sms`, or a phone value).
pub fn answer(rc: &dyn Rc, pending: &Pending, answer: &str) -> Result<Progress, SignInError> {
    let res = rc.call(
        "config/update",
        json!({
            "name": REMOTE,
            "parameters": {},
            "opt": { "nonInteractive": true, "continue": true, "state": pending.state, "result": answer.trim() },
        }),
    );
    match res {
        Ok(out) => Ok(next(&out)),
        Err(e) => {
            let e = SignInError::from(e);
            // A rejected code can be retried in the same session: rclone
            // keeps its auth session. Anything else starts over.
            if e.problem() == Some(Problem::WrongCode) {
                Err(e)
            } else {
                forget_remote(rc);
                Err(e)
            }
        }
    }
}

/// Check that iCloud Drive answers with the new session: list the root of
/// `fs` (`icloud:` in production). Known account-setting problems come back
/// as [`SignInError::Problem`]; the session is then discarded so the next
/// attempt starts clean (§9.4 step 6).
pub fn verify_drive(rc: &dyn Rc, fs: &str) -> Result<usize, SignInError> {
    match rc.call(
        "operations/list",
        json!({ "fs": fs, "remote": "", "opt": { "dirsOnly": true } }),
    ) {
        Ok(v) => Ok(v.get("list").and_then(Value::as_array).map_or(0, Vec::len)),
        Err(e) => {
            let e = SignInError::from(e);
            if e.problem().is_some_and(Problem::discard_session) || e.problem().is_some_and(Problem::needs_sign_in) {
                forget_remote(rc);
            }
            Err(e)
        }
    }
}

/// Remove the saved session (sign-out).
pub fn sign_out(rc: &dyn Rc) -> Result<(), RcError> {
    rc.call("config/delete", json!({ "name": REMOTE })).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Scripted rc: answers in order, records calls.
    struct Script {
        answers: Mutex<Vec<Result<Value, RcError>>>,
        calls: Mutex<Vec<(String, Value)>>,
    }
    impl Script {
        fn new(a: Vec<Result<Value, RcError>>) -> Self {
            Self {
                answers: Mutex::new(a.into_iter().rev().collect()),
                calls: Mutex::new(vec![]),
            }
        }
        fn calls(&self) -> Vec<(String, Value)> {
            self.calls.lock().unwrap().clone()
        }
    }
    impl Rc for Script {
        fn call(&self, method: &str, params: Value) -> Result<Value, RcError> {
            self.calls.lock().unwrap().push((method.into(), params));
            self.answers.lock().unwrap().pop().unwrap_or(Ok(json!({})))
        }
    }
    fn fail(m: &str) -> Result<Value, RcError> {
        Err(RcError::Failed {
            method: "x".into(),
            status: 500,
            message: m.into(),
        })
    }

    #[test]
    fn device_code_then_done() {
        let rc = Script::new(vec![
            Ok(
                json!({"State": "2fa_do", "Option": {"Name": "config_2fa", "Help": "Two-factor authentication: enter your 2FA code or type 'sms' for a text message"}, "Error": ""}),
            ),
            Ok(json!({"State": "", "Option": null, "Error": ""})),
        ]);
        let Progress::Ask(p) = start(&rc, " me@example.com ", "pw").unwrap() else {
            panic!()
        };
        assert!(matches!(
            &p.step,
            Step::Code {
                sms: false,
                error: None,
                ..
            }
        ));
        assert_eq!(answer(&rc, &p, " 123456 ").unwrap(), Progress::SessionSaved);
        let calls = rc.calls();
        assert_eq!(calls[0].0, "config/create");
        assert_eq!(calls[0].1["parameters"]["apple_id"], "me@example.com");
        assert_eq!(calls[0].1["opt"]["obscure"], true);
        assert_eq!(calls[1].1["opt"]["state"], "2fa_do");
        assert_eq!(calls[1].1["opt"]["result"], "123456");
    }

    #[test]
    fn sms_fallback_steps() {
        let rc = Script::new(vec![
            Ok(
                json!({"State": "2fa_sms_select", "Option": {"Name": "config_2fa_phone", "Help": "Select phone number for SMS verification",
                "Examples": [{"Value": "1_sms", "Help": "+1 (•••) •••-••12"}, {"Value": "2_voice", "Help": "+44 ••••• •••34"}]}}),
            ),
            Ok(
                json!({"State": "2fa_sms_1_sms", "Option": {"Name": "config_2fa_sms", "Help": "Enter the verification code sent to +1 (•••) •••-••12"}}),
            ),
        ]);
        let p = Pending {
            state: "2fa_do".into(),
            step: Step::Question {
                prompt: String::new(),
                error: None,
            },
        };
        let Progress::Ask(p) = answer(&rc, &p, "sms").unwrap() else {
            panic!()
        };
        let Step::ChoosePhone { options, .. } = &p.step else {
            panic!("{p:?}")
        };
        assert_eq!(options.len(), 2);
        assert_eq!(options[0].value, "1_sms");
        let Progress::Ask(p) = answer(&rc, &p, "1_sms").unwrap() else {
            panic!()
        };
        assert!(matches!(&p.step, Step::Code { sms: true, prompt, .. } if prompt.contains("••12")));
    }

    #[test]
    fn errors_are_classified_and_session_forgotten() {
        let rc = Script::new(vec![fail("sign in failed: incorrect username or password")]);
        let e = start(&rc, "me@example.com", "bad").unwrap_err();
        assert_eq!(e.problem(), Some(Problem::WrongPassword));
        assert_eq!(rc.calls()[1].0, "config/delete");

        // A wrong code keeps the session for another try.
        let rc = Script::new(vec![fail("validate2FACode failed: HTTP error 400")]);
        let p = Pending {
            state: "2fa_do".into(),
            step: Step::Done,
        };
        assert_eq!(
            answer(&rc, &p, "000000").unwrap_err().problem(),
            Some(Problem::WrongCode)
        );
        assert_eq!(rc.calls().len(), 1);

        // Blank code: rclone answers with Error + the same state.
        let rc = Script::new(vec![Ok(
            json!({"State": "2fa_do", "Option": {"Name": "config_2fa", "Help": "code?"}, "Error": "2FA codes can't be blank"}),
        )]);
        let Progress::Ask(p) = answer(&rc, &p, "").unwrap() else {
            panic!()
        };
        assert!(matches!(&p.step, Step::Code { error: Some(e), .. } if e.contains("blank")));

        assert!(start(&rc, "", "x").is_err());
    }

    #[test]
    fn verify_drive_maps_412_and_discards_session() {
        let rc = Script::new(vec![fail(
            r#"requestPCS(iclouddrive): HTTP error 412 (412 Precondition Failed) returned body: "{\"message\":\"User has not disabled iCloud DRS.\",\"status\":\"failure\"}""#,
        )]);
        let e = verify_drive(&rc, "icloud:").unwrap_err();
        assert_eq!(e.problem(), Some(Problem::WebAccessOff));
        assert!(e.explain().contains("Access iCloud Data on the Web"));
        assert_eq!(rc.calls()[1].0, "config/delete");

        let rc = Script::new(vec![Ok(json!({"list": [{"Name": "Documents"}, {"Name": "Rustash"}]}))]);
        assert_eq!(verify_drive(&rc, "icloud:").unwrap(), 2);
        assert_eq!(rc.calls()[0].1["opt"]["dirsOnly"], true);
    }

    #[test]
    fn reverify_needs_saved_remote() {
        let rc = Script::new(vec![Ok(json!({"remotes": []}))]);
        assert_eq!(reverify(&rc).unwrap_err().problem(), Some(Problem::NotSignedIn));
        let rc = Script::new(vec![
            Ok(json!({"remotes": ["icloud"]})),
            Ok(json!({"State": "2fa_do", "Option": {"Name": "config_2fa", "Help": "code"}})),
        ]);
        assert!(matches!(reverify(&rc).unwrap(), Progress::Ask(_)));
        assert_eq!(rc.calls()[1].0, "config/update");
        assert_eq!(rc.calls()[1].1["parameters"], json!({}));
    }
}
