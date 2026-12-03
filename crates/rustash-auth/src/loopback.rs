//! One-shot loopback listener for the authorization-code redirect
//! (RFC 8252 §7.3). Binds `127.0.0.1` on a random port (and `[::1]` on the
//! same port when the redirect host is `localhost`, so a browser that
//! resolves `localhost` to IPv6 still reaches it), waits for
//! `GET /?code=…&state=…`, answers with a short page and closes.

use crate::AuthError;
use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

/// Result of the redirect.
#[derive(Debug, PartialEq, Eq)]
pub struct Redirect {
    pub code: String,
}

/// A bound loopback listener.
pub struct Loopback {
    listeners: Vec<TcpListener>,
    port: u16,
    host: &'static str,
}

impl Loopback {
    /// Bind a random port. `host` is the redirect host (`localhost` or `127.0.0.1`).
    pub fn bind(host: &'static str) -> Result<Self, AuthError> {
        let v4 = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
            .map_err(|e| AuthError::Network(format!("cannot open a local port for the sign-in: {e}")))?;
        let port = v4.local_addr().map_err(|e| AuthError::Network(e.to_string()))?.port();
        let mut listeners = vec![v4];
        if host == "localhost"
            && let Ok(v6) = TcpListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port)))
        {
            listeners.push(v6);
        }
        for l in &listeners {
            l.set_nonblocking(true).map_err(|e| AuthError::Network(e.to_string()))?;
        }
        Ok(Self { listeners, port, host })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// The redirect URI to register in the authorization request.
    pub fn redirect_uri(&self) -> String {
        format!("http://{}:{}/", self.host, self.port)
    }

    /// Wait for the redirect carrying `state`. Other requests (favicon,
    /// probes) get a 404 and are ignored.
    pub fn wait(&self, state: &str, timeout: Duration, cancelled: &dyn Fn() -> bool) -> Result<Redirect, AuthError> {
        let deadline = Instant::now() + timeout;
        loop {
            if cancelled() {
                return Err(AuthError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(AuthError::Timeout);
            }
            let mut got = None;
            for l in &self.listeners {
                match l.accept() {
                    Ok((s, _)) => {
                        got = Some(s);
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(AuthError::Network(e.to_string())),
                }
            }
            let Some(stream) = got else {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            if let Some(r) = handle(stream, state)? {
                return Ok(r);
            }
        }
    }
}

fn respond(mut s: &TcpStream, status: &str, title: &str, text: &str) {
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>Rustash</title>\
         <style>body{{font-family:system-ui,sans-serif;display:grid;place-items:center;height:90vh;color:#1f2328}}\
         div{{text-align:center;max-width:420px}}h1{{font-size:20px}}p{{color:#57606a}}</style></head>\
         <body><div><h1>{title}</h1><p>{text}</p></div></body></html>"
    );
    let _ = write!(
        s,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    );
    let _ = s.flush();
}

fn handle(stream: TcpStream, state: &str) -> Result<Option<Redirect>, AuthError> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return Ok(None);
    }
    // Drain headers so the browser sees a clean response.
    let mut h = String::new();
    while reader.read_line(&mut h).is_ok_and(|n| n > 2) {
        h.clear();
    }
    let target = line.split_whitespace().nth(1).unwrap_or("");
    let Some(query) = target.strip_prefix("/?") else {
        respond(&stream, "404 Not Found", "Not found", "");
        return Ok(None);
    };
    let mut code = None;
    let mut got_state = None;
    let mut error = None;
    let mut desc = None;
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        match &*k {
            "code" => code = Some(v.into_owned()),
            "state" => got_state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            "error_description" => desc = Some(v.into_owned()),
            _ => {}
        }
    }
    if got_state.as_deref() != Some(state) {
        respond(
            &stream,
            "400 Bad Request",
            "Sign-in not recognised",
            "This response does not belong to the sign-in Rustash started. Return to Rustash and try again.",
        );
        return Ok(None);
    }
    if let Some(e) = error {
        respond(
            &stream,
            "200 OK",
            "Sign-in was not completed",
            "You can close this tab and return to Rustash.",
        );
        return Err(if e == "access_denied" {
            AuthError::Denied("sign-in was declined in the browser".into())
        } else {
            AuthError::Protocol(desc.unwrap_or(e))
        });
    }
    match code {
        Some(code) => {
            respond(
                &stream,
                "200 OK",
                "Rustash is signed in",
                "You can close this tab and return to Rustash.",
            );
            Ok(Some(Redirect { code }))
        }
        None => {
            respond(&stream, "400 Bad Request", "Missing code", "");
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(port: u16, path: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        let mut out = String::new();
        let _ = std::io::Read::read_to_string(&mut s, &mut out);
        out
    }

    #[test]
    fn accepts_matching_state_only() {
        let lb = Loopback::bind("127.0.0.1").unwrap();
        let port = lb.port();
        assert!(lb.redirect_uri().starts_with("http://127.0.0.1:"));
        let t = std::thread::spawn(move || {
            let a = get(port, "/favicon.ico");
            let b = get(port, "/?code=nope&state=other");
            let c = get(port, "/?code=abc%2F1&state=s1");
            (a, b, c)
        });
        let r = lb.wait("s1", Duration::from_secs(10), &|| false).unwrap();
        assert_eq!(r.code, "abc/1");
        let (a, b, c) = t.join().unwrap();
        assert!(a.starts_with("HTTP/1.1 404"));
        assert!(b.starts_with("HTTP/1.1 400"));
        assert!(c.contains("signed in"));
    }

    #[test]
    fn denied_and_timeout_and_cancel() {
        let lb = Loopback::bind("localhost").unwrap();
        assert!(lb.redirect_uri().starts_with("http://localhost:"));
        let port = lb.port();
        let t = std::thread::spawn(move || get(port, "/?error=access_denied&state=s"));
        assert!(matches!(
            lb.wait("s", Duration::from_secs(10), &|| false),
            Err(AuthError::Denied(_))
        ));
        t.join().unwrap();
        assert!(matches!(
            lb.wait("s", Duration::from_millis(200), &|| false),
            Err(AuthError::Timeout)
        ));
        assert!(matches!(
            lb.wait("s", Duration::from_secs(10), &|| true),
            Err(AuthError::Cancelled)
        ));
    }
}
