# Rustash website (GitHub Pages)

Static homepage, privacy policy and terms for Google / Microsoft brand
verification (decision D11, plan §9.3). Plain HTML + CSS, no build step.
Deployed by `.github/workflows/pages.yml`.

## Placeholders to replace before publishing

The GitHub links point at https://github.com/Athysc/rustash.

| Placeholder | Where | Replace with |
|---|---|---|
| `rustash.example` | `support@` / `privacy@` addresses in all three pages | Athy's domain (and working mailboxes or forwarding on it) |

Find them all with: `grep -rn "rustash.example" site docs`

## Before publishing

- The privacy policy describes Rustash **as designed for v1** (plan §7–9): encrypted
  vault, OAuth scopes, iCloud via the rclone sidecar, update checks via GitHub.
  Re-read it against the shipped app before each release and bump "Last updated".
- These pages are a plain-language draft, not legal advice.

## Setup (once)

1. Push the repo to GitHub. Settings → Pages → Build and deployment → Source: **GitHub Actions**.
2. Run the "Website (GitHub Pages)" workflow (or push a change under `site/`).
3. Settings → Pages → Custom domain: enter the domain, then add the DNS records GitHub shows
   (apex: `A`/`AAAA` records to GitHub Pages; `www`: `CNAME` to `<owner>.github.io`). Enable **Enforce HTTPS**.
4. Verify the domain in GitHub (Settings → Pages → verified domains) to prevent takeover.
5. Verify the same domain in Google Search Console (see `docs/oauth-runbook.md`).

Preview locally: `python3 -m http.server -d site 8000`, then open http://localhost:8000.
