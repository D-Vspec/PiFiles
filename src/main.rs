//! pifiles: a tiny file server. PUT/DELETE with a bearer token write/remove a file; GET serves files and listings.
//!
//!   FILES_TOKEN=... FILES_ROOT=/data FILES_ADDR=0.0.0.0:8000 pifiles
//!   pifiles --test        self-check
//!
//! Writes come only from containers on an internal Docker network; reads are for the tailnet (tailscale serve).
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use tiny_http::{Header, Method, Request, Response, Server};

const MAX_BYTES: u64 = 100 << 20;

/// URL path -> path under root, or None if it could leave root or uses odd characters.
/// "" / "/" is the root itself; a trailing "/" is allowed (directories).
fn resolve(root: &Path, url_path: &str) -> Option<PathBuf> {
    let p = url_path.split('?').next().unwrap_or("").trim_start_matches('/');
    let p = p.strip_suffix('/').unwrap_or(p);
    if p.is_empty() {
        return Some(root.to_path_buf());
    }
    let ok_char = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    let mut out = root.to_path_buf();
    for seg in p.split('/') {
        if seg.is_empty() || seg.starts_with('.') || !seg.chars().all(ok_char) {
            return None; // also rejects "..", "." and hidden/temp files
        }
        out.push(seg);
    }
    Some(out)
}

/// constant-time comparison of the Authorization header with "Bearer <token>"
fn authorized(header: Option<&str>, token: &str) -> bool {
    let want = format!("Bearer {token}");
    let got = header.unwrap_or("");
    !token.is_empty() && got.len() == want.len() && got.bytes().zip(want.bytes()).fold(0, |a, (x, y)| a | (x ^ y)) == 0
}

/// write through a temp file + rename, so a reader never sees half a file
fn store(path: &Path, body: &[u8]) -> std::io::Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_file_name(format!(".{}.tmp{}", path.file_name().unwrap().to_string_lossy(), std::process::id()));
    fs::write(&tmp, body)?;
    fs::rename(&tmp, path)
}

fn listing(dir: &Path, url_path: &str) -> std::io::Result<String> {
    let mut names: Vec<String> = fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned() + if e.path().is_dir() { "/" } else { "" })
        .filter(|n| !n.starts_with('.'))
        .collect();
    names.sort();
    // names are limited to [A-Za-z0-9._-] by resolve() on upload, so no escaping is needed for files we wrote;
    // anything else in the folder is escaped anyway
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    let items: String = names.iter().map(|n| format!("<li><a href=\"{0}\">{0}</a></li>\n", esc(n))).collect();
    Ok(format!("<!DOCTYPE html><meta charset=utf-8><meta name=viewport content=\"width=device-width\">\
                <title>{0}</title><h1>{0}</h1><ul>\n{1}</ul>", esc(url_path), items))
}

fn mime(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "pdf" => "application/pdf",
        "html" => "text/html; charset=utf-8",
        "txt" | "md" => "text/plain; charset=utf-8",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        _ => "application/octet-stream",
    }
}

fn header(k: &str, v: &str) -> Header {
    Header::from_bytes(k, v).unwrap()
}

fn text(code: u16, msg: &str) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(msg.to_string()).with_status_code(code)
}

fn handle(mut req: Request, root: &Path, token: &str) {
    let url = req.url().to_string();
    let Some(path) = resolve(root, &url) else {
        let _ = req.respond(text(400, "bad path\n"));
        return;
    };
    let _ = match req.method() {
        Method::Put => {
            let auth = req.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.as_str().to_string());
            if !authorized(auth.as_deref(), token) {
                req.respond(text(401, "unauthorized\n"))
            } else if path == root || url.ends_with('/') {
                req.respond(text(400, "PUT needs a file path\n"))
            } else if req.body_length().is_some_and(|n| n as u64 > MAX_BYTES) {
                req.respond(text(413, "too large\n"))
            } else {
                let mut body = Vec::new();
                match req.as_reader().take(MAX_BYTES + 1).read_to_end(&mut body) {
                    Ok(_) if body.len() as u64 > MAX_BYTES => req.respond(text(413, "too large\n")),
                    Ok(_) => match store(&path, &body) {
                        Ok(()) => req.respond(text(201, &format!("/{}\n", path.strip_prefix(root).unwrap().display()))),
                        Err(e) => req.respond(text(500, &format!("{e}\n"))),
                    },
                    Err(e) => req.respond(text(400, &format!("{e}\n"))),
                }
            }
        }
        Method::Delete => {
            let auth = req.headers().iter().find(|h| h.field.equiv("Authorization")).map(|h| h.value.as_str().to_string());
            if !authorized(auth.as_deref(), token) {
                req.respond(text(401, "unauthorized\n"))
            } else if !path.is_file() {
                req.respond(text(404, "not a file\n")) // files only: never a directory
            } else {
                match fs::remove_file(&path) {
                    Ok(()) => req.respond(text(204, "")),
                    Err(e) => req.respond(text(500, &format!("{e}\n"))),
                }
            }
        }
        Method::Get | Method::Head => {
            if path.is_dir() {
                if !url.split('?').next().unwrap_or("").ends_with('/') {
                    // relative links in the listing need the trailing slash
                    req.respond(text(301, "").with_header(header("Location", &format!("{}/", url.split('?').next().unwrap()))))
                } else {
                    match listing(&path, &url) {
                        Ok(html) => req.respond(Response::from_string(html).with_header(header("Content-Type", "text/html; charset=utf-8"))),
                        Err(e) => req.respond(text(500, &format!("{e}\n"))),
                    }
                }
            } else {
                match fs::File::open(&path) {
                    Ok(f) => req.respond(Response::from_file(f).with_header(header("Content-Type", mime(&path)))),
                    Err(_) => req.respond(text(404, "not found\n")),
                }
            }
        }
        _ => req.respond(text(405, "GET, PUT or DELETE\n")),
    };
}

fn test() {
    let root = std::env::temp_dir().join(format!("pifiles-test-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    assert_eq!(resolve(&root, "/"), Some(root.clone()));
    assert_eq!(resolve(&root, "/papers/2026-12/a-b_c.pdf"), Some(root.join("papers/2026-12/a-b_c.pdf")));
    assert_eq!(resolve(&root, "/papers/"), Some(root.join("papers")));
    for bad in ["/../etc/passwd", "/a/../../x", "/a//b", "/.hidden", "/a b.pdf", "/a%2e%2e/x", "/a/./b"] {
        assert_eq!(resolve(&root, bad), None, "{bad}");
    }
    assert!(authorized(Some("Bearer s3cret"), "s3cret"));
    assert!(!authorized(Some("Bearer s3cres"), "s3cret") && !authorized(None, "s3cret") && !authorized(Some("Bearer "), ""));
    let f = resolve(&root, "/papers/2026-12/x.pdf").unwrap();
    store(&f, b"%PDF-1.4").unwrap();
    assert_eq!(fs::read(&f).unwrap(), b"%PDF-1.4");
    let html = listing(&root.join("papers"), "/papers/").unwrap();
    assert!(html.contains("href=\"2026-12/\""), "{html}");
    assert!(!listing(&root.join("papers/2026-12"), "/").unwrap().contains(".x.pdf.tmp"));
    assert_eq!(mime(&f), "application/pdf");
    fs::remove_dir_all(&root).unwrap();
    println!("ok");
}

fn main() {
    if std::env::args().any(|a| a == "--test") {
        return test();
    }
    let token = std::env::var("FILES_TOKEN").unwrap_or_default();
    if token.len() < 16 {
        eprintln!("FILES_TOKEN must be set (16+ characters)");
        std::process::exit(1);
    }
    let root = PathBuf::from(std::env::var("FILES_ROOT").unwrap_or_else(|_| "/data".into()));
    let addr = std::env::var("FILES_ADDR").unwrap_or_else(|_| "0.0.0.0:8000".into());
    let server = Server::http(&addr).expect("bind");
    eprintln!("pifiles: serving {} on {addr}", root.display());
    // ponytail: one request at a time; a few uploads a day and one reader. Spawn per request if it ever lags.
    for req in server.incoming_requests() {
        handle(req, &root, &token);
    }
}
