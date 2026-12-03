# OAuth registration runbook (distributor: Athy)

How to register the Google and Microsoft OAuth clients that Rustash ships with,
so end users only click *Sign in* (decision D3, plan §9.1–9.3). Do this once.
The resulting **client IDs are not secrets**; they go into
`crates/rustash-auth/src/clients.rs`.

> Consoles change their menus often. Anything marked **(verify in console)** is
> my best understanding as of 2026-12 and should be checked on screen.
> Placeholder domain below: `rustash.example`. Replace it with the real domain
> everywhere (see `site/README.md`).

## 0. Prerequisites

- [ ] Domain chosen and DNS access available.
- [ ] `site/` published on GitHub Pages under that domain, with HTTPS, and these URLs load:
  - `https://rustash.example/` (homepage)
  - `https://rustash.example/privacy.html`
  - `https://rustash.example/terms.html`
- [ ] A support mailbox on the domain (e.g. `support@rustash.example`) that you read.
- [ ] A 120×120 px PNG logo (export `src-tauri/icons/icon.svg`, e.g.
      `rsvg-convert -w 120 -h 120 src-tauri/icons/icon.svg -o logo-120.png`).

## 1. Google Search Console: verify the domain

Google brand verification requires that the domains on the consent screen are
verified **by an account that is Owner or Editor of the Cloud project**.

1. Open <https://search.google.com/search-console> with the Google account you will use for the Cloud project.
2. Add property → **Domain** → `rustash.example`.
3. Add the `TXT` record it shows (`google-site-verification=...`) at your DNS provider. Wait for DNS, click **Verify**.
4. Keep the TXT record permanently; removing it un-verifies the domain.

## 2. Google Cloud: project, API, consent screen, client

Google's console calls the consent-screen area **Google Auth Platform**
(Branding / Audience / Data access / Clients) **(verify in console)**.

### 2.1 Project and API
1. <https://console.cloud.google.com/projectcreate> → name **Rustash**. Note the project ID.
   **This project and its client ID must live for the app's whole lifetime**: with
   `drive.file`, files uploaded under one client ID are invisible to another (plan §9.3).
2. APIs & Services → Library → **Google Drive API** → Enable.

### 2.2 Branding (consent screen)
Google Auth Platform → **Branding**:
- App name: **Rustash** (must match the homepage and the publisher name, D11)
- User support email: `support@rustash.example`
- App logo: the 120×120 PNG (uploading a logo is what triggers brand verification)
- Application home page: `https://rustash.example/`
- Privacy policy: `https://rustash.example/privacy.html`
- Terms of service: `https://rustash.example/terms.html`
- Authorized domains: `rustash.example`
- Developer contact email: your address

### 2.3 Audience
- User type: **External**.
- While testing: status **Testing**, add your own Google account under *Test users*.
  Refresh tokens issued in Testing **expire after 7 days**, so scripted backups will need re-sign-in weekly during this period.
- When ready (after §2.6): **Publish app** → status **In production**.

### 2.4 Data access (scopes)
- Add exactly one scope: `https://www.googleapis.com/auth/drive.file` (listed as non-sensitive).
- Do **not** add `.../auth/drive` (restricted; requires an annual security assessment).
- Open item: to show "Signed in as …", Rustash can call Drive `about.get?fields=user`, which
  should work with `drive.file` alone **(verify during Phase 2)**. If not, add the
  non-sensitive `openid` + `email` scopes and update the privacy policy.

### 2.5 Clients
1. Clients → **Create client** → Application type **Desktop app** → name `Rustash desktop`.
2. Copy the **Client ID** (and the client secret Google shows).
   - For Desktop clients Google documents the secret as **not confidential**; Rustash embeds it
     like the ID and uses PKCE. Whether the token endpoint still requires it with PKCE is a Phase 2 check (plan §9.1).
   - Desktop clients accept loopback redirects `http://127.0.0.1:<any port>` without registering them **(verify in console)**.
3. Optional, for headless Linux (`rustash auth login gdrive --device-code`): the device flow needs a
   separate client of type **TVs and Limited Input devices**, and `drive.file` must be on Google's
   allowed device-flow scope list **(verify in console / Google's device-flow docs before relying on it)**.

### 2.6 Brand verification
1. Google Auth Platform → **Verification Center** (or the Branding page) → submit for verification.
2. Expect questions by email to the developer contact; reviews of non-sensitive-scope apps typically
   take a few business days **(verify; no SLA)**.
3. After approval: Audience → **Publish app** (In production).

### 2.7 Record the values
- `crates/rustash-auth/src/clients.rs`: `GOOGLE_CLIENT_ID` (and the desktop secret constant when Phase 2 adds it).
- Note the project ID and owning account in your password manager. Add a second owner to the project so it cannot be lost with one account.

## 3. Microsoft Entra: app registration for OneDrive

### 3.1 Tenant
Registering apps requires a Microsoft Entra tenant. With a personal Microsoft account you may first
need to create a free tenant (e.g. via an Azure free account or the Microsoft 365 Developer Program)
**(verify in console: requirements, including whether a card is needed, change frequently)**.

### 3.2 Register the app
<https://entra.microsoft.com> → Identity → Applications → **App registrations** → New registration:
- Name: **Rustash** (OneDrive names the app folder after the app, i.e. `Apps/Rustash` **(verify after first sign-in)**).
- Supported account types: **Personal Microsoft accounts only** (v1 target, plan §9.2).
  Choose "Accounts in any organizational directory and personal Microsoft accounts" only if work/school support is wanted later; that also brings publisher verification.
- Redirect URI: platform **Public client/native (mobile & desktop)**, value `http://localhost`.
  Microsoft allows any port on `localhost` for public clients **(verify in console; if needed also add `http://127.0.0.1`)**.

### 3.3 Authentication
- Advanced settings → **Allow public client flows: Yes** (needed for device code in the CLI).
- Do **not** create a client secret or certificate. Rustash is a public client using PKCE.

### 3.4 API permissions
Microsoft Graph → **Delegated**:
- `Files.ReadWrite.AppFolder`
- `User.Read`
- `offline_access`

No admin consent is needed for personal accounts. Remove any other default permission you did not add on purpose.

### 3.5 Branding & properties
- Home page URL: `https://rustash.example/`
- Terms of service URL: `https://rustash.example/terms.html`
- Privacy statement URL: `https://rustash.example/privacy.html`
- Logo: the same icon.
- **Publisher domain**: verify `rustash.example`. Entra asks you to host
  `https://rustash.example/.well-known/microsoft-identity-association.json` containing the
  application ID. Add that file under `site/.well-known/`, deploy, then click Verify.
  Check the URL actually serves after deployment (dot-folders on GitHub Pages: **verify**).
- Publisher verification (blue "verified" badge, needs a Microsoft Partner account) is **not** needed for personal accounts in v1.

### 3.6 Record the values
- **Application (client) ID** → `crates/rustash-auth/src/clients.rs` `MICROSOFT_CLIENT_ID`.
- Authority for personal accounts: `https://login.microsoftonline.com/consumers`.

## 4. After registration

- [ ] Both client IDs committed in `clients.rs` (Phase 2 wires them up).
- [ ] Google consent screen shows "Rustash", logo, and the domain; status In production.
- [ ] Microsoft consent screen shows "Rustash" and the verified publisher domain.
- [ ] Privacy policy re-read against the final scopes.
- [ ] Credentials for both consoles stored safely, with a second admin/owner where possible.
