//! Local test certificates (2026-12-02, a real run): a local site served with a certificate from mkcert's own root is
//! trusted by the browser, but not by PHP, curl, Python or Node, whose own CA files lack that root, so a step's check
//! on the site failed with "unable to get local issuer certificate" and the run asked the owner. That is the runner's
//! own job: the processes Jagnar starts (agents, checks, test builds) trust the computer's local roots too.
//!
//! Nothing machine-wide changes. Jagnar writes its own bundle (the CA file the tools already use, plus the local root)
//! in its data folder, and points the processes it starts at it: PHP through an extra ini file in its scan folder
//! (`curl.cainfo`, `openssl.cafile`), curl, OpenSSL and Python through `CURL_CA_BUNDLE`, `SSL_CERT_FILE` and
//! `REQUESTS_CA_BUNDLE`, Node through `NODE_EXTRA_CA_CERTS` (it adds). A variable the owner set is left as it is.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What was set up, said once to the run (the check lists it with what Jagnar does itself).
pub const SAID: &str = "Trusted this computer's local test certificate (mkcert) for the run's agents and checks, so \
                        local https sites can be tested without --insecure.";

/// The local roots that make test certificates on this computer: mkcert's (`CAROOT`, else its default folder).
pub fn local_roots() -> Vec<PathBuf> {
    let dir = std::env::var_os("CAROOT")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(mkcert_default_dir);
    dir.map(|d| d.join("rootCA.pem"))
        .filter(|f| is_pem(f))
        .into_iter()
        .collect()
}

fn mkcert_default_dir() -> Option<PathBuf> {
    let env = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        return env("LOCALAPPDATA").map(|d| d.join("mkcert"));
    }
    if cfg!(target_os = "macos") {
        return env("HOME").map(|h| h.join("Library/Application Support/mkcert"));
    }
    env("XDG_DATA_HOME")
        .or_else(|| env("HOME").map(|h| h.join(".local/share")))
        .map(|d| d.join("mkcert"))
}

fn is_pem(f: &Path) -> bool {
    std::fs::read_to_string(f).is_ok_and(|t| t.contains("-----BEGIN CERTIFICATE-----"))
}

/// A CA file full enough to stand for the public roots (a few certificates are not a bundle).
fn is_bundle(f: &Path) -> bool {
    std::fs::read_to_string(f).is_ok_and(|t| t.matches("-----BEGIN CERTIFICATE-----").count() >= 20)
}

/// The CA file the tools use now: PHP's `curl.cainfo` / `openssl.cafile`, a CA variable set for the process, else the
/// system's bundle (Linux, macOS). None on Windows with no PHP bundle: Jagnar then only adds (Node).
fn base_bundle() -> Option<PathBuf> {
    let from_php = php_ca_files();
    let from_env = ["SSL_CERT_FILE", "CURL_CA_BUNDLE", "REQUESTS_CA_BUNDLE"]
        .into_iter()
        .filter_map(|k| {
            std::env::var_os(k)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        });
    let system = [
        "/etc/ssl/certs/ca-certificates.crt",
        "/etc/pki/tls/certs/ca-bundle.crt",
        "/etc/ssl/cert.pem",
    ]
    .into_iter()
    .map(PathBuf::from);
    from_php
        .into_iter()
        .chain(from_env)
        .chain(system)
        .find(|f| is_bundle(f))
}

/// The CA files PHP is set to use (asked from the `php` on the PATH; none without one).
fn php_ca_files() -> Vec<PathBuf> {
    let mut c = std::process::Command::new("php");
    c.args([
        "-r",
        "echo ini_get('curl.cainfo'), PHP_EOL, ini_get('openssl.cafile'), PHP_EOL;",
    ])
    .stdin(std::process::Stdio::null())
    .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(|l| l.trim().trim_matches('"'))
                .filter(|l| !l.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}

/// The variables for a process Jagnar starts. Empty when this computer has no local root.
pub fn env() -> Vec<(String, String)> {
    static MADE: Mutex<Option<Vec<(String, String)>>> = Mutex::new(None);
    let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
    // Made once; again when its bundle went (a cleaned data folder).
    let still = made.as_ref().is_some_and(|vars| {
        vars.iter()
            .filter(|(k, _)| k == "SSL_CERT_FILE")
            .all(|(_, v)| Path::new(v).exists())
    });
    if !still {
        let roots = local_roots();
        let base = if roots.is_empty() {
            None
        } else {
            base_bundle()
        };
        let dir = crate::paths::data_dir().join("local-trust");
        *made = Some(make(&dir, &roots, base.as_deref(), &|k| {
            std::env::var(k).ok()
        }));
    }
    made.clone().unwrap_or_default()
}

/// Something is set up for the processes Jagnar starts (said to the run once).
pub fn active() -> bool {
    !env().is_empty()
}

/// Writes the bundle and PHP's ini file in `dir` and answers the variables. `var` reads the process's own variables
/// (one the owner set is never replaced; PHP's scan folder is added to).
fn make(
    dir: &Path,
    roots: &[PathBuf],
    base: Option<&Path>,
    var: &dyn Fn(&str) -> Option<String>,
) -> Vec<(String, String)> {
    let root_texts: Vec<String> = roots
        .iter()
        .filter_map(|r| std::fs::read_to_string(r).ok())
        .collect();
    if root_texts.is_empty() || std::fs::create_dir_all(dir).is_err() {
        return vec![];
    }
    let unset = |k: &str| var(k).filter(|v| !v.trim().is_empty()).is_none();
    let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
    let mut out: Vec<(String, String)> = vec![];
    let roots_file = dir.join("local-roots.pem");
    if std::fs::write(&roots_file, root_texts.join("\n")).is_ok() && unset("NODE_EXTRA_CA_CERTS") {
        out.push(("NODE_EXTRA_CA_CERTS".into(), slash(&roots_file)));
    }
    let Some(base_text) = base.and_then(|b| std::fs::read_to_string(b).ok()) else {
        return out;
    };
    let bundle = dir.join("ca-bundle.pem");
    let mut text = base_text;
    for r in &root_texts {
        if !text.contains(r.trim()) {
            text.push('\n');
            text.push_str(r);
        }
    }
    if std::fs::write(&bundle, text).is_err() {
        return out;
    }
    for k in ["SSL_CERT_FILE", "CURL_CA_BUNDLE", "REQUESTS_CA_BUNDLE"] {
        if unset(k) {
            out.push((k.into(), slash(&bundle)));
        }
    }
    // PHP reads the ini files of its scan folder after php.ini, so these win; a leading separator keeps PHP's own
    // scan folder (and one the owner set stays first).
    let php = dir.join("php");
    let ini = format!(
        "; Jagnar: local test certificates trusted for the processes it starts.\ncurl.cainfo=\"{b}\"\nopenssl.cafile=\"{b}\"\n",
        b = slash(&bundle)
    );
    if std::fs::create_dir_all(&php).is_ok()
        && std::fs::write(php.join("zz-jagnar-local-trust.ini"), ini).is_ok()
    {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let own = php.to_string_lossy().to_string();
        let scan = match var("PHP_INI_SCAN_DIR").filter(|v| !v.trim().is_empty()) {
            Some(v) => format!("{v}{sep}{own}"),
            None => format!("{sep}{own}"),
        };
        out.push(("PHP_INI_SCAN_DIR".into(), scan));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CERT: &str = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";

    fn get<'a>(vars: &'a [(String, String)], k: &str) -> Option<&'a str> {
        vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
    }

    #[test]
    fn a_local_root_and_a_base_bundle_make_one_bundle_for_every_tool_and_php_reads_it_last() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("rootCA.pem");
        std::fs::write(
            &root,
            "-----BEGIN CERTIFICATE-----\nLOCALROOT\n-----END CERTIFICATE-----\n",
        )
        .unwrap();
        let base = t.path().join("cacert.pem");
        std::fs::write(&base, CERT.repeat(25)).unwrap();
        let dir = t.path().join("trust");
        let vars = make(&dir, &[root], Some(&base), &|_| None);
        let bundle = get(&vars, "SSL_CERT_FILE").unwrap();
        let text = std::fs::read_to_string(bundle).unwrap();
        assert!(
            text.starts_with(CERT) && text.contains("LOCALROOT"),
            "{text}"
        );
        assert_eq!(get(&vars, "CURL_CA_BUNDLE"), Some(bundle));
        assert_eq!(get(&vars, "REQUESTS_CA_BUNDLE"), Some(bundle));
        assert!(
            get(&vars, "NODE_EXTRA_CA_CERTS")
                .unwrap()
                .ends_with("local-roots.pem")
        );
        let scan = get(&vars, "PHP_INI_SCAN_DIR").unwrap();
        let sep = if cfg!(windows) { ';' } else { ':' };
        assert!(scan.starts_with(sep), "keeps PHP's own scan folder: {scan}");
        let ini =
            std::fs::read_to_string(dir.join("php").join("zz-jagnar-local-trust.ini")).unwrap();
        assert!(ini.contains(&format!("curl.cainfo=\"{bundle}\"")), "{ini}");
        assert!(ini.contains(&format!("openssl.cafile=\"{bundle}\"")));
        assert!(
            !bundle.contains('\\'),
            "forward slashes: PHP reads \\b as an escape"
        );
    }

    #[test]
    fn what_the_owner_set_stays_and_without_a_base_only_node_is_added_to() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("rootCA.pem");
        std::fs::write(&root, CERT).unwrap();
        let owner = |k: &str| match k {
            "SSL_CERT_FILE" => Some("/own/ca.pem".to_string()),
            "PHP_INI_SCAN_DIR" => Some("/own/php".to_string()),
            _ => None,
        };
        let base = t.path().join("cacert.pem");
        std::fs::write(&base, CERT.repeat(25)).unwrap();
        let vars = make(
            &t.path().join("a"),
            std::slice::from_ref(&root),
            Some(&base),
            &owner,
        );
        assert_eq!(get(&vars, "SSL_CERT_FILE"), None);
        assert!(
            get(&vars, "PHP_INI_SCAN_DIR")
                .unwrap()
                .starts_with("/own/php")
        );
        let vars = make(&t.path().join("b"), &[root], None, &|_| None);
        assert_eq!(
            vars.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
            ["NODE_EXTRA_CA_CERTS"]
        );
        assert!(make(&t.path().join("c"), &[], Some(&base), &|_| None).is_empty());
    }

    #[test]
    fn a_short_file_is_not_a_bundle() {
        let t = tempfile::tempdir().unwrap();
        let f = t.path().join("one.pem");
        std::fs::write(&f, CERT).unwrap();
        assert!(!is_bundle(&f));
        std::fs::write(&f, CERT.repeat(20)).unwrap();
        assert!(is_bundle(&f));
    }
}
