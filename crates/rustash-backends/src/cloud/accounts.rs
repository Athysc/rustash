//! Account bookkeeping (plan §9.4): sign-in completion, sign-out, who is
//! signed in and the storage quota.
//!
//! Tokens live only in the vault. The state DB keeps the display facts
//! (email, quota, "sign in again") so status screens work without
//! unlocking the vault.

use super::http::{Call, http_error};
use super::{Cloud, kind_of};
use rustash_auth::{AuthError, Provider, TokenSet, session};
use rustash_core::backend::BackendError;
use rustash_core::cancel::Cancel;
use rustash_core::state::AccountRow;

/// Who is signed in and how full the storage is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountInfo {
    pub email: String,
    pub display_name: Option<String>,
    pub quota_used: Option<u64>,
    pub quota_total: Option<u64>,
}

fn num(v: &serde_json::Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

/// Read the account's identity and quota from the provider.
pub fn fetch_info(cloud: &Cloud, p: Provider) -> Result<AccountInfo, BackendError> {
    let api = cloud.api(p).map_err(super::http::auth_to_backend)?;
    let ep = cloud.endpoints(p);
    let c = Cancel::new();
    match p {
        Provider::Microsoft => {
            let me = api.send(&Call::new("GET", format!("{}/me", ep.api)), &c)?;
            if !me.ok() {
                return Err(http_error("account", "me", &me));
            }
            let me = me.json();
            let drive = api.send(&Call::new("GET", format!("{}/me/drive", ep.api)), &c)?;
            let q = if drive.ok() {
                drive.json()["quota"].clone()
            } else {
                serde_json::Value::Null
            };
            Ok(AccountInfo {
                email: me["mail"]
                    .as_str()
                    .or_else(|| me["userPrincipalName"].as_str())
                    .unwrap_or("Microsoft account")
                    .to_owned(),
                display_name: me["displayName"].as_str().map(str::to_owned),
                quota_used: num(&q["used"]),
                quota_total: num(&q["total"]),
            })
        }
        Provider::Google => {
            let r = api.send(
                &Call::new(
                    "GET",
                    format!(
                        "{}/about?fields=user(displayName,emailAddress),storageQuota(limit,usage)",
                        ep.api
                    ),
                ),
                &c,
            )?;
            if !r.ok() {
                return Err(http_error("account", "about", &r));
            }
            let v = r.json();
            Ok(AccountInfo {
                email: v["user"]["emailAddress"]
                    .as_str()
                    .unwrap_or("Google account")
                    .to_owned(),
                display_name: v["user"]["displayName"].as_str().map(str::to_owned),
                quota_used: num(&v["storageQuota"]["usage"]),
                // Unlimited plans report no limit.
                quota_total: num(&v["storageQuota"]["limit"]),
            })
        }
    }
}

fn now_rfc3339() -> String {
    humantime::format_rfc3339_seconds(std::time::SystemTime::now()).to_string()
}

/// Store fresh tokens (creating the vault on first use), read the account
/// and record it. Replaces any previous account of this provider.
pub fn complete_sign_in(cloud: &Cloud, p: Provider, tokens: &TokenSet) -> Result<AccountRow, AuthError> {
    let vault = cloud.vault_or_create()?;
    {
        let mut v = vault.lock().unwrap_or_else(|e| e.into_inner());
        session::save_tokens(&mut v, p, tokens)?;
    }
    cloud.forget_tokens(p);
    let info = fetch_info(cloud, p).map_err(|e| match e {
        BackendError::SignInNeeded(m) => AuthError::Expired(m),
        BackendError::Unavailable(m) => AuthError::Network(m),
        other => AuthError::Protocol(other.to_string()),
    })?;
    let row = AccountRow {
        provider: kind_of(p).as_str().to_owned(),
        account: info.email,
        display_name: info.display_name,
        signed_in_at: now_rfc3339(),
        quota_used: info.quota_used,
        quota_total: info.quota_total,
        quota_at: Some(now_rfc3339()),
        needs_reauth: false,
        last_error: None,
    };
    cloud
        .state()
        .and_then(|s| s.put_account(&row).map_err(|e| e.to_string()))
        .map_err(AuthError::Protocol)?;
    Ok(row)
}

/// Forget the provider's tokens and account record. Tokens are removed if
/// the vault can be unlocked; the account record is removed regardless.
/// Returns whether tokens were removed.
pub fn sign_out(cloud: &Cloud, p: Provider) -> Result<bool, AuthError> {
    let removed = match cloud.vault() {
        Ok(v) => {
            let mut v = v.lock().unwrap_or_else(|e| e.into_inner());
            v.reload().map_err(AuthError::Vault)?;
            session::remove_tokens(&mut v, p)?
        }
        Err(AuthError::NotSignedIn) => false,
        Err(e) => return Err(e),
    };
    cloud.forget_tokens(p);
    if let Ok(s) = cloud.state() {
        let _ = s.delete_account(kind_of(p).as_str());
    }
    Ok(removed)
}

/// Re-read the quota (and confirm the sign-in still works).
pub fn refresh(cloud: &Cloud, p: Provider) -> Result<AccountInfo, BackendError> {
    let name = kind_of(p).as_str();
    match fetch_info(cloud, p) {
        Ok(info) => {
            if let Ok(s) = cloud.state() {
                let _ = s.set_account_quota(name, info.quota_used, info.quota_total);
                let _ = s.set_account_reauth(name, false, None);
            }
            Ok(info)
        }
        Err(e) => {
            if let (BackendError::SignInNeeded(m), Ok(s)) = (&e, cloud.state()) {
                let _ = s.set_account_reauth(name, true, Some(m));
            }
            Err(e)
        }
    }
}
