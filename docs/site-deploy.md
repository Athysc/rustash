# Deploying the website to the VPS

`site/` is plain static HTML + CSS (no build step). It is served from Athy's VPS
under a sub-path (decision D11):

| Page | URL |
|---|---|
| Homepage | `https://static.scdevspace.com/rustash/` |
| Privacy policy | `https://static.scdevspace.com/rustash/privacy.html` |
| Terms of use | `https://static.scdevspace.com/rustash/terms.html` |

All links in `site/` are relative, so the pages work under `/rustash/` without changes.

## 1. Copy the files (rsync)

Pick a directory on the VPS, e.g. `/srv/static/rustash`. From the repo root:

```sh
rsync -avz --delete --chmod=D755,F644 \
  site/ <user>@<vps-host>:<remote-path>/rustash/
# example: rsync -avz --delete --chmod=D755,F644 site/ deploy@vps.example:/srv/static/rustash/
```

- The trailing `/` on `site/` copies its *contents*. `--delete` removes files that no longer exist in `site/`.
- Add `--dry-run` first to see what would change.
- `site/README.md` is harmless to publish; add `--exclude README.md` to skip it.

## 2. Web server

Both examples assume the files are in `/srv/static/rustash/` and that
`static.scdevspace.com` already points at the VPS (`A`/`AAAA` records).

### nginx (HTTPS with certbot / Let's Encrypt)

```nginx
server {
    listen 80;
    listen [::]:80;
    server_name static.scdevspace.com;
    return 301 https://$host$request_uri;
}

server {
    listen 443 ssl;
    listen [::]:443 ssl;
    http2 on;
    server_name static.scdevspace.com;

    ssl_certificate     /etc/letsencrypt/live/static.scdevspace.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/static.scdevspace.com/privkey.pem;

    # Document root for the whole host. With root, /rustash/x maps to /srv/static/rustash/x.
    root /srv/static;

    # /rustash -> /rustash/ so relative links resolve against the directory.
    location = /rustash { return 301 /rustash/; }

    location /rustash/ {
        index index.html;
        try_files $uri $uri/ =404;

        # HTML: always revalidate so policy changes show up immediately.
        location ~* \.html$ { add_header Cache-Control "no-cache"; }
        # Assets: short cache (file names are not fingerprinted).
        location ~* \.(css|svg|png|ico)$ { add_header Cache-Control "public, max-age=86400"; }
    }

    # Optional Microsoft publisher-domain file (see §4). Lives at the DOMAIN ROOT.
    location = /.well-known/microsoft-identity-association.json {
        default_type application/json;
    }
}
```

If the files live somewhere else (not `<root>/rustash`), use `alias` instead of `root`.
With `alias`, **both** the location and the path must end in `/`:

```nginx
location /rustash/ {
    alias /var/www/rustash-site/;   # /rustash/privacy.html -> /var/www/rustash-site/privacy.html
    index index.html;
    try_files $uri $uri/ =404;
}
```

Certificate (first time): `sudo certbot --nginx -d static.scdevspace.com`
(or `certbot certonly --webroot` if you manage the config by hand). Certbot's timer renews it.
Check and reload: `sudo nginx -t && sudo systemctl reload nginx`.

### Caddy (automatic HTTPS)

Caddy gets and renews the Let's Encrypt certificate by itself once ports 80/443 reach it.

```caddy
static.scdevspace.com {
    # /rustash -> /rustash/
    redir /rustash /rustash/ 301

    # root is the parent dir: /rustash/x maps to /srv/static/rustash/x
    handle /rustash/* {
        root * /srv/static
        file_server
    }

    @html path /rustash/ *.html
    header @html Cache-Control "no-cache"
    @assets path *.css *.svg *.png *.ico
    header @assets Cache-Control "public, max-age=86400"

    # Optional Microsoft publisher-domain file (see §4), at the DOMAIN ROOT
    handle /.well-known/microsoft-identity-association.json {
        root * /srv/static
        header Content-Type application/json
        file_server
    }
}
```

If the files are elsewhere, strip the prefix instead:
`handle_path /rustash/* { root * /var/www/rustash-site; file_server }`.
Reload: `sudo systemctl reload caddy`.

## 3. Check after each deploy

```sh
for p in "" privacy.html terms.html style.css favicon.svg; do
  curl -sS -o /dev/null -w "%{http_code} %{url_effective}\n" "https://static.scdevspace.com/rustash/$p"
done
curl -sSI https://static.scdevspace.com/rustash | grep -iE '^(HTTP|location)'   # expect 301 -> /rustash/
```

All must be `200` over HTTPS, with no login, no redirect to another domain, and no
interstitial (Google's reviewers fetch these pages directly).

## 4. Microsoft publisher domain (optional)

Entra's publisher-domain verification fetches
`https://static.scdevspace.com/.well-known/microsoft-identity-association.json`,
that is the **root of the host**, not `/rustash/.well-known/...`. Put the file at
`/srv/static/.well-known/microsoft-identity-association.json` (outside `site/`) and serve
it as `application/json` (config above). It is only needed if you verify a publisher
domain for the Microsoft app; it is not required for personal-account sign-in in v1.

## 5. Google brand-verification checklist

- [ ] `https://static.scdevspace.com/rustash/` (homepage) and
      `https://static.scdevspace.com/rustash/privacy.html` load over **HTTPS** with a valid
      certificate and **without any login**.
- [ ] The homepage **links to the privacy policy** (header and footer do).
- [ ] The homepage names the app exactly as the consent screen: **Rustash**.
- [ ] The privacy policy describes the Google data use (`drive.file`) and includes the
      Limited Use statement (it does).
- [ ] Consent screen → **Authorized domains**: `scdevspace.com`.
- [ ] `scdevspace.com` verified in Google Search Console as a **Domain property** (DNS `TXT`
      record), by an account that is Owner/Editor of the Cloud project. Keep the TXT record.
- [ ] Consent screen URLs: home `https://static.scdevspace.com/rustash/`, privacy
      `https://static.scdevspace.com/rustash/privacy.html`, terms
      `https://static.scdevspace.com/rustash/terms.html`; support email `athy.scdev@gmail.com`.

See [`oauth-runbook.md`](oauth-runbook.md) for the full Google and Microsoft registration steps.
