//! The client against a scripted server.
//!
//! The server here is a few lines of HTTP/1.1 over a real socket, answering
//! from a script and recording what it was sent. That is enough to pin what
//! the client is responsible for — URLs, headers, retries, decoding, the wait
//! loop — without standing up the real application, which the flake's
//! `sisctl-e2e` check does against `simulated-fleet`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use sismatic_client::api::{ErrorCode, Rejection};
use sismatic_client::{Client, ClientError, Host, Options, Target, Wait};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

/// One request as the server saw it.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

type Script = Arc<Mutex<Vec<(u16, String)>>>;
type Log = Arc<Mutex<Vec<Seen>>>;

async fn handle<S>(stream: S, script: Script, log: Log)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
        return;
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or_default().to_owned();
    let path = parts.next().unwrap_or_default().to_owned();
    let mut headers = Vec::new();
    let mut length = 0usize;
    loop {
        let mut h = String::new();
        reader.read_line(&mut h).await.unwrap();
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        let (k, v) = h.split_once(':').unwrap();
        if k.eq_ignore_ascii_case("content-length") {
            length = v.trim().parse().unwrap();
        }
        headers.push((k.trim().to_owned(), v.trim().to_owned()));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.unwrap();
    log.lock().unwrap().push(Seen {
        method,
        path,
        headers,
        body: String::from_utf8(body).unwrap(),
    });
    let (status, body) = {
        let mut script = script.lock().unwrap();
        if script.is_empty() {
            (500, r#"{"error":"script exhausted"}"#.to_owned())
        } else {
            script.remove(0)
        }
    };
    let reply = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = reader.into_inner();
    stream.write_all(reply.as_bytes()).await.unwrap();
    stream.shutdown().await.ok();
}

/// A TCP server answering `script` in order; returns its host and the log.
async fn tcp_server(script: Vec<(u16, &str)>) -> (Host, Log) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let script: Script = Arc::new(Mutex::new(
        script.into_iter().map(|(s, b)| (s, b.to_owned())).collect(),
    ));
    let log: Log = Arc::default();
    let (s, l) = (Arc::clone(&script), Arc::clone(&log));
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(handle(stream, Arc::clone(&s), Arc::clone(&l)));
        }
    });
    (Host::parse(&format!("http://{addr}")).unwrap(), log)
}

fn fast() -> Options {
    Options {
        timeout: Duration::from_secs(5),
        attempts: 3,
        backoff: Duration::from_millis(1),
        ..Options::default()
    }
}

const ACCEPTED: &str = r#"{"batch":null,"writes":[{"id":"w-1","device":"Hall A","epoch":1}]}"#;

fn record(state: &str) -> String {
    let status = match state {
        "succeeded" => {
            r#"{"state":"succeeded","value":{"type":"ack","value":"RcdrY1"}}"#.to_owned()
        }
        "failed" => r#"{"state":"failed","reason":"device said E12"}"#.to_owned(),
        other => format!(r#"{{"state":"{other}"}}"#),
    };
    format!(
        r#"{{"id":"w-1","device":"Hall A","intent":{{"kind":"start_recording"}},"batch":null,"epoch":1,"status":{status},"attempts":1,"enqueued_at":"2026-12-15T00:00:00Z","updated_at":"2026-12-15T00:00:00Z","not_before":"2026-12-15T00:00:00Z"}}"#
    )
}

#[tokio::test]
async fn an_id_stays_one_path_segment() {
    let (host, log) = tcp_server(vec![(404, r#"{"error":"no","code":"unknown_device"}"#)]).await;
    let client = Client::with_options(host, fast()).unwrap();
    let err = client.device("Hall A/1").await.unwrap_err();
    assert!(err.is_not_found());
    assert_eq!(
        log.lock().unwrap()[0].path,
        "/v1/inventory/devices/Hall%20A%2F1"
    );
}

#[tokio::test]
async fn a_retried_write_reuses_its_idempotency_key() {
    let (host, log) = tcp_server(vec![(503, "{}"), (202, ACCEPTED)]).await;
    let client = Client::with_options(host, fast()).unwrap();
    let sub = client
        .start_recording(&Target::device("Hall A"), None)
        .await
        .unwrap();
    let seen = log.lock().unwrap().clone();
    assert_eq!(seen.len(), 2, "one retry after the 503");
    assert_eq!(seen[0].method, "POST");
    assert_eq!(seen[0].path, "/v1/writes/devices/Hall%20A/recording/start");
    let first = seen[0]
        .header("idempotency-key")
        .expect("a key is always sent");
    assert_eq!(seen[1].header("idempotency-key"), Some(first));
    assert_eq!(sub.idempotency_key, first);
    assert_eq!(sub.ids().collect::<Vec<_>>(), ["w-1"]);
}

/// The server refuses a name its catalog does not list, before queuing
/// anything; the client passes that refusal on with its code and does not retry.
#[tokio::test]
async fn an_unknown_metadata_name_is_the_servers_refusal_and_is_not_retried() {
    let (host, log) = tcp_server(vec![(
        400,
        r#"{"error":"no metadata register named 'TITEL'","code":"bad_instruction"}"#,
    )])
    .await;
    let client = Client::with_options(host, fast()).unwrap();
    let err = client
        .set_metadata(&Target::device("Hall A"), "titel", "Wk 4", None)
        .await
        .unwrap_err();
    assert_eq!(err.code(), Some(ErrorCode::BadInstruction), "{err:?}");
    assert!(err.to_string().contains("TITEL"), "{err}");
    let seen = log.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "one PUT, no catalog fetch and no retry");
    assert_eq!(
        (seen[0].method.as_str(), seen[0].path.as_str()),
        ("PUT", "/v1/writes/devices/Hall%20A/metadata/titel")
    );
}

#[tokio::test]
async fn a_caller_key_is_sent_as_given_and_a_500_is_not_retried() {
    let (host, log) = tcp_server(vec![(500, r#"{"error":"store down","code":"internal"}"#)]).await;
    let client = Client::with_options(host, fast()).unwrap();
    let err = client
        .set_metadata(
            &Target::group("room 5"),
            "title",
            "Wk 4",
            Some("k-7".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(err.code(), Some(ErrorCode::Internal));
    let seen = log.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "one PUT and no retry");
    let put = &seen[0];
    assert_eq!(put.method, "PUT");
    assert_eq!(put.path, "/v1/writes/groups/room%205/metadata/title");
    assert_eq!(put.header("idempotency-key"), Some("k-7"));
    assert_eq!(put.body, r#"{"value":"Wk 4"}"#);
}

#[tokio::test]
async fn a_refusal_keeps_its_code_rejection_and_message() {
    let (host, _) = tcp_server(vec![(
        409,
        r#"{"error":"atrium-101 is already recording","code":"conflict","rejection":"already_recording"}"#,
    )])
    .await;
    let client = Client::with_options(host, fast()).unwrap();
    match client
        .start_recording(&Target::device("atrium-101"), None)
        .await
        .unwrap_err()
    {
        ClientError::Api {
            status,
            code,
            rejection,
            message,
        } => {
            assert_eq!(status, 409);
            assert_eq!(code, Some(ErrorCode::Conflict));
            assert_eq!(rejection, Some(Rejection::AlreadyRecording));
            assert_eq!(message, "atrium-101 is already recording");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn wait_follows_a_write_to_its_outcome() {
    let pending = record("pending");
    let in_flight = record("in_flight");
    let done = record("succeeded");
    let (host, log) = tcp_server(vec![
        (202, ACCEPTED),
        (200, &pending),
        (200, &in_flight),
        (200, &done),
    ])
    .await;
    let client = Client::with_options(host, fast()).unwrap();
    let sub = client
        .start_recording(&Target::device("Hall A"), None)
        .await
        .unwrap();
    let wait = Wait {
        timeout: Duration::from_secs(5),
        interval: Duration::from_millis(1),
        max_interval: Duration::from_millis(2),
    };
    let records = client.wait(&sub, wait).await.unwrap();
    assert_eq!(records.len(), 1);
    assert!(sismatic_client::settled(&records[0]));
    assert_eq!(log.lock().unwrap().last().unwrap().path, "/v1/writes/w-1");
}

#[tokio::test]
async fn a_failed_write_is_an_error_carrying_its_record() {
    let failed = record("failed");
    let (host, _) = tcp_server(vec![(202, ACCEPTED), (200, &failed)]).await;
    let client = Client::with_options(host, fast()).unwrap();
    let sub = client
        .reboot(&Target::device("Hall A"), None)
        .await
        .unwrap();
    let err = client.wait(&sub, Wait::default()).await.unwrap_err();
    assert!(matches!(err, ClientError::WriteFailed { .. }), "{err:?}");
    assert!(err.to_string().contains("device said E12"));
    assert_eq!(err.records().len(), 1);
}

#[tokio::test]
async fn running_out_of_time_reports_the_writes_still_open() {
    let pending = record("pending");
    let (host, _) = tcp_server(vec![(202, ACCEPTED), (200, &pending), (200, &pending)]).await;
    let client = Client::with_options(host, fast()).unwrap();
    let sub = client
        .stop_recording(&Target::device("Hall A"), None)
        .await
        .unwrap();
    let wait = Wait {
        timeout: Duration::from_millis(5),
        interval: Duration::from_millis(10),
        max_interval: Duration::from_millis(10),
    };
    let err = client.wait(&sub, wait).await.unwrap_err();
    assert!(matches!(err, ClientError::WaitTimedOut { .. }), "{err:?}");
    assert!(err.to_string().contains("w-1"));
}

#[tokio::test]
async fn resolve_asks_devices_then_groups() {
    let (host, log) = tcp_server(vec![
        (404, r#"{"error":"no device","code":"unknown_device"}"#),
        (
            200,
            r#"{"id":"room-5","members":["a","b"],"barrier_timeout_secs":15,"barrier":"fail_batch"}"#,
        ),
    ])
    .await;
    let client = Client::with_options(host, fast()).unwrap();
    assert_eq!(
        client.resolve("room-5").await.unwrap(),
        Target::group("room-5")
    );
    let paths: Vec<_> = log.lock().unwrap().iter().map(|s| s.path.clone()).collect();
    assert_eq!(
        paths,
        [
            "/v1/inventory/devices/room-5",
            "/v1/inventory/groups/room-5"
        ]
    );
}

#[tokio::test]
async fn nobody_listening_is_unreachable_after_every_try() {
    // Bind and drop, so the port is known to be closed.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let host = Host::parse(&format!("127.0.0.1:{port}")).unwrap();
    let client = Client::with_options(host, fast()).unwrap();
    let err = client.health().await.unwrap_err();
    assert!(matches!(err, ClientError::Unreachable { .. }), "{err:?}");
    assert!(err.to_string().contains("SISMATIC_HOST"));
}

#[cfg(unix)]
#[tokio::test]
async fn the_same_calls_work_over_a_unix_socket() {
    let dir = std::env::temp_dir().join(format!("sis-client-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.sock");
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    let script: Script = Arc::new(Mutex::new(vec![(200, r#"{"status":"ok"}"#.to_owned())]));
    let log: Log = Arc::default();
    let (s, l) = (Arc::clone(&script), Arc::clone(&log));
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        handle(stream, s, l).await;
    });
    let host = Host::parse(&format!("unix://{}", path.display())).unwrap();
    let client = Client::with_options(host, fast()).unwrap();
    client.health().await.unwrap();
    assert_eq!(log.lock().unwrap()[0].path, "/health_check");
    let _ = std::fs::remove_dir_all(&dir);
}
