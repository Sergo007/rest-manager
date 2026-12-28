//! A server that asks for a client certificate (`openssl s_server -Verify`) is answered when the
//! job has one, as PEM files, with an encrypted key, or as PKCS#12. Skipped where there is no
//! `openssl` to make the certificates and be the server.

use postman_collection::Request;
use rest_engine::{Certificate, Clients, HostCertificate, Job, Options, Scopes, run};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

fn openssl(dir: &Path, args: &[&str]) -> bool {
    Command::new("openssl").args(args).current_dir(dir).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success())
}

async fn code(port: u16, options: Options) -> Result<u16, String> {
    let job = Job {
        name: "mtls".into(),
        request: Request::new("GET", &format!("https://localhost:{port}/")),
        auth: None,
        pre: Vec::new(),
        post: Vec::new(),
        scopes: Scopes::default(),
        options,
    };
    let outcome = run(job, Arc::new(Clients::default()), Arc::new(|_| {})).await;
    match outcome.response {
        Some(response) => Ok(response.code),
        None => Err(outcome.error.unwrap_or_default()),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_client_certificate_opens_a_server_that_asks_for_one() {
    let dir = std::env::temp_dir().join(format!("rest-engine-mtls-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let made = openssl(&dir, &["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "server.key", "-out", "server.crt", "-days", "2", "-subj", "/CN=localhost"])
        && openssl(&dir, &["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "client.key", "-out", "client.crt", "-days", "2", "-subj", "/CN=client"])
        && openssl(&dir, &["pkcs8", "-topk8", "-v2", "aes-256-cbc", "-in", "client.key", "-out", "client.enc.key", "-passout", "pass:sesame"])
        && openssl(&dir, &["pkcs12", "-export", "-inkey", "client.key", "-in", "client.crt", "-out", "client.pfx", "-passout", "pass:sesame"]);
    if !made {
        eprintln!("no openssl: skipped");
        return;
    }
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut server = Command::new("openssl")
        .args(["s_server", "-accept", &port.to_string(), "-cert", "server.crt", "-key", "server.key", "-CAfile", "client.crt", "-Verify", "1", "-www"])
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    for _ in 0..50 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
    let open = Options { verify_tls: false, ..Default::default() };
    let with = |certificate: Certificate| Options { certificate: Some(certificate), ..open.clone() };

    let refused = code(port, open.clone()).await;
    let pem = code(port, with(Certificate { crt: path("client.crt"), key: path("client.key"), ..Default::default() })).await;
    let encrypted = code(port, with(Certificate { crt: path("client.crt"), key: path("client.enc.key"), passphrase: "sesame".into(), ..Default::default() })).await;
    let wrong = code(port, with(Certificate { crt: path("client.crt"), key: path("client.enc.key"), passphrase: "no".into(), ..Default::default() })).await;
    let pfx = code(port, with(Certificate { pfx: path("client.pfx"), passphrase: "sesame".into(), ..Default::default() })).await;
    let missing = code(port, with(Certificate { crt: path("nothing.crt"), ..Default::default() })).await;
    let by_host = |host: String| Options {
        host_certificates: vec![HostCertificate { host, certificate: Certificate { pfx: path("client.pfx"), passphrase: "sesame".into(), ..Default::default() } }],
        ..open.clone()
    };
    let host = code(port, by_host(format!("localhost:{port}"))).await;
    let other_host = code(port, by_host("localhost".into())).await;

    let _ = server.kill();
    let _ = server.wait();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(refused.is_err(), "{refused:?}");
    assert_eq!(pem, Ok(200));
    assert_eq!(encrypted, Ok(200));
    assert!(wrong.as_ref().is_err_and(|error| error.contains("passphrase")), "{wrong:?}");
    assert_eq!(pfx, Ok(200));
    assert!(missing.as_ref().is_err_and(|error| error.contains("nothing.crt")), "{missing:?}");
    assert_eq!(host, Ok(200));
    assert!(other_host.is_err(), "the port is not the host's: {other_host:?}");
}
