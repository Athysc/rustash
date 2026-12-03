# Rustash website

Static homepage, privacy policy and terms for Google / Microsoft brand
verification (decision D11, plan §9.3). Plain HTML + CSS, no build step.

Hosted on Athy's VPS as static files:

| Page | URL |
|---|---|
| Homepage | https://static.scdevspace.com/rustash/ |
| Privacy policy | https://static.scdevspace.com/rustash/privacy.html |
| Terms of use | https://static.scdevspace.com/rustash/terms.html |

Contact address on all pages: `athy.scdev@gmail.com`. GitHub links point at
https://github.com/Athysc/rustash.

Deploy: see [`docs/site-deploy.md`](../docs/site-deploy.md) (nginx / Caddy, rsync,
Google brand-verification checklist).

## Rules for editing

- The site is served under the `/rustash/` sub-path. Use **relative** links and
  asset paths only (`privacy.html`, `style.css`, `./`). Never start a path with `/`.
- Each page carries a `<link rel="canonical">` with its full public URL; keep it in
  sync if a page is renamed.

## Before publishing

- The privacy policy describes Rustash **as designed for v1** (plan §7–9): encrypted
  vault, OAuth scopes, iCloud via the rclone sidecar, update checks via GitHub.
  Re-read it against the shipped app before each release and bump "Last updated".
- These pages are a plain-language draft, not legal advice.

Preview locally under the same sub-path as production:

```sh
tmp=$(mktemp -d) && ln -s "$PWD/site" "$tmp/rustash" && python3 -m http.server -d "$tmp" 8000
# open http://localhost:8000/rustash/
```
