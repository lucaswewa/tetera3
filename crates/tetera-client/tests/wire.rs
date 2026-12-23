//! The client against teta-wot itself: a Thing of every kind of affordance, served in
//! process under the API's prefix on a port the system picks, failing as Tetera's Things do
//! (`tetera_api_core::error`); and a server of canned answers, for what teta-wot never says.

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use teta_wot::http::Subscriber;
use teta_wot::prelude::*;
use tetera_api_core::error::{self as tetera_errors, Problem};
use tetera_client::socket::Notification;
use tetera_client::{API_PREFIX, Client, Kind, Status};
use tetera_core::ErrorKind;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

/// How long a test waits for what it expects before it fails: a safety net, never a measure.
const NET: Duration = Duration::from_secs(10);

/// What a binary stream's client asks for.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
struct Ask {
    /// The size of each message, in bytes: at least 8.
    #[serde(default)]
    size: usize,
}

/// A bench of every kind of affordance.
#[derive(Thing)]
pub struct Bench {
    /// A level, written, observed and reset.
    #[property(default = 1.5)]
    level: Prop<f64>,
    /// How many have been added: read only.
    #[property(default = 0, readonly)]
    count: Prop<i64>,
    /// A number from 0 to 10.
    #[property(default = 0, ge = 0, le = 10)]
    bounded: Prop<i64>,
    /// Each count, as it was added.
    #[event]
    ticked: Event<i64>,
    /// A camera's view.
    #[stream]
    view: MjpegStream,
    /// Whether `faulty` fails.
    failing: AtomicBool,
}

#[thing_impl]
impl Bench {
    /// Adds `step` to the count, and says so.
    #[action]
    async fn add(&self, #[param(default = 1)] step: i64) -> Result<i64, ActionError> {
        self.count.update(|count| *count += step)?;
        let count = self.count.get();
        self.ticked.emit(count);
        Ok(count)
    }

    /// Does nothing, at once.
    #[action]
    async fn nothing(&self) {}

    /// Holds until it is cancelled.
    #[action]
    async fn hold(&self, ctx: ActionCtx) -> Result<(), ActionError> {
        Err(ctx.cancelled().await.into())
    }

    /// Fails with an error of `kind`, as Tetera's actions do.
    #[action]
    async fn fail(&self, kind: String) -> Result<(), ActionError> {
        let kind: ErrorKind = serde_json::from_value(json!(kind)).expect("a kind");
        let error = tetera_core::Error::new(kind, "the stage stalled");
        Err(tetera_errors::action(error))
    }

    /// A reading that fails while `failing` says so, as a device's does.
    #[property]
    async fn faulty(&self) -> Result<i64, PropertyError> {
        if !self.failing.load(Ordering::SeqCst) {
            return Ok(42);
        }
        let error = tetera_core::Error::hardware("the stage's alarm");
        Err(tetera_errors::property(error, None))
    }

    /// A route beside the Things, as Tetera's are, that finds nothing.
    #[endpoint(get, "dataset")]
    async fn dataset(&self) -> Result<String, Problem> {
        Err(Problem(tetera_core::Error::not_found("no dataset 7")))
    }

    /// Counts, each message the count padded to the size asked for.
    #[binary_stream]
    async fn counts(&self, subscriber: Subscriber<Ask>) {
        let mut tick = tokio::time::interval(Duration::from_millis(2));
        for count in 0_u64.. {
            tokio::select! {
                () = subscriber.closed() => return,
                _ = tick.tick() => {
                    let mut message = vec![0_u8; subscriber.params().size.max(8)];
                    message[..8].copy_from_slice(&count.to_le_bytes());
                    subscriber.send(message);
                }
            }
        }
    }
}

/// The bench, served, and a client of it.
struct Served {
    client: Client,
    bench: Arc<Bench>,
    _stop: oneshot::Sender<()>,
}

/// Serves a bench under the API's prefix, as the server does its Things.
async fn serve() -> Served {
    let bench = Arc::new(Bench::default());
    let server = ThingServer::builder()
        .api_prefix(tetera_api_core::API_PREFIX)
        .thing_arc("bench", bench.clone())
        .build()
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let (stop, stopped) = oneshot::channel::<()>();
    tokio::spawn(server.serve_with(listener, async {
        let _ = stopped.await;
    }));
    Served {
        client: Client::at(at),
        bench,
        _stop: stop,
    }
}

/// `run`'s outcome, or a failure if it doesn't come within the net.
async fn within<T>(run: impl Future<Output = T>) -> T {
    tokio::time::timeout(NET, run)
        .await
        .expect("within the net")
}

#[tokio::test]
async fn properties_are_read_written_and_reset_at_their_forms() {
    assert_eq!(API_PREFIX, tetera_api_core::API_PREFIX);
    let served = serve().await;
    let client = &served.client;
    assert!(client.things().await.unwrap().contains_key("bench"));
    assert!(client.descriptions().await.unwrap().contains_key("bench"));
    let bench = client.thing("bench").await.unwrap();
    assert_eq!(bench.name(), "bench");
    assert!(bench.description().properties["count"].is_read_only());
    assert_eq!(bench.read::<f64>("level").await.unwrap(), 1.5);
    bench.write("level", 2.5).await.unwrap();
    assert_eq!(bench.read::<f64>("level").await.unwrap(), 2.5);
    bench.reset("level").await.unwrap();
    assert_eq!(bench.read::<f64>("level").await.unwrap(), 1.5);
    bench
        .write_many(json!({"level": 3.0, "bounded": 4}))
        .await
        .unwrap();
    let all = bench.read_all().await.unwrap();
    assert_eq!(
        (all["level"].clone(), all["bounded"].clone()),
        (json!(3.0), json!(4))
    );
    // The bench's stream is served, as its own.
    assert!(served.bench.view.is_streaming());
}

#[tokio::test]
async fn a_value_refused_names_its_field_a_fault_is_the_server_s_and_nothing_absent_is_sent() {
    let served = serve().await;
    let bench = served.client.thing("bench").await.unwrap();
    let refused = bench.write("bounded", 11).await.unwrap_err();
    assert_eq!(
        (refused.kind(), refused.status()),
        (Kind::Invalid, Some(422))
    );
    assert_eq!(refused.fields().len(), 1, "{refused}");
    assert_eq!(refused.fields()[0].check, "less_than_equal", "{refused}");
    assert_eq!(refused.call(), Some("PUT /api/v1/bench/bounded"));
    assert_eq!(bench.read::<i64>("faulty").await.unwrap(), 42);
    served.bench.failing.store(true, Ordering::SeqCst);
    let fault = bench.read::<i64>("faulty").await.unwrap_err();
    assert_eq!(fault.kind(), Kind::Server);
    assert_eq!(fault.reason(), Some(ErrorKind::Hardware), "{fault}");
    assert!(fault.message().contains("the stage's alarm"), "{fault}");
    assert_eq!(tetera_core::Error::from(fault).kind(), ErrorKind::Hardware);
    // What the description lacks is never sent.
    let absent = bench.read::<f64>("nowhere").await.unwrap_err();
    assert_eq!(absent.kind(), Kind::Absent);
    assert_eq!(
        absent.message(),
        "the Thing `bench` has no property `nowhere`"
    );
    let read_only = bench.write("count", 3).await.unwrap_err();
    assert_eq!(read_only.kind(), Kind::Absent, "{read_only}");
    // Sent anyway, the server refuses it.
    let sent = served.client.put_json("bench/count", 3).await.unwrap_err();
    assert_eq!(sent.kind(), Kind::Refused, "{sent}");
    assert_eq!(bench.read::<i64>("count").await.unwrap(), 0);
}

#[tokio::test]
async fn actions_run_to_their_output_or_their_error() {
    let served = serve().await;
    let bench = served.client.thing("bench").await.unwrap();
    assert_eq!(bench.run::<i64>("add", ()).await.unwrap(), 1, "its default");
    assert_eq!(
        bench.run::<i64>("add", json!({"step": 2})).await.unwrap(),
        3
    );
    assert_eq!(bench.invocations("add").await.unwrap().len(), 2);
    bench.run::<()>("nothing", ()).await.unwrap();
    let mut invocation = bench.invoke("add", ()).await.unwrap();
    let record = within(invocation.wait()).await.unwrap();
    assert_eq!(
        (record.status, record.output.clone()),
        (Status::Completed, Some(json!(4)))
    );

    let failed = bench
        .run::<()>("fail", json!({"kind": "hardware"}))
        .await
        .unwrap_err();
    assert_eq!(
        (failed.kind(), failed.reason()),
        (Kind::Failed, Some(ErrorKind::Hardware))
    );
    assert_eq!(failed.message(), "hardware: the stage stalled");
    assert_eq!(failed.body().unwrap()["status"], "error");
    let busy = bench
        .run::<()>("fail", json!({"kind": "busy"}))
        .await
        .unwrap_err();
    assert_eq!(
        (busy.kind(), busy.status()),
        (Kind::Busy, Some(409)),
        "{busy}"
    );
    assert!(
        busy.message().starts_with("busy: the stage stalled"),
        "{busy}"
    );
    let internal = bench
        .run::<()>("fail", json!({"kind": "internal"}))
        .await
        .unwrap_err();
    assert_eq!(internal.kind(), Kind::Failed, "{internal}");

    let refused = bench
        .invoke("add", json!({"step": "two"}))
        .await
        .unwrap_err();
    assert_eq!(refused.kind(), Kind::Invalid);
    assert_eq!(refused.fields()[0].path, "step", "{refused}");
    let absent = bench.invoke("nowhere", ()).await.unwrap_err();
    assert_eq!(absent.kind(), Kind::Absent);
}

#[tokio::test]
async fn an_invocation_is_cancelled_once() {
    let served = serve().await;
    let bench = served.client.thing("bench").await.unwrap();
    let mut held = bench.invoke("hold", ()).await.unwrap();
    assert!(!held.has_ended());
    assert!(held.cancel().await.unwrap(), "the cancel was taken");
    let cancelled = within(held.output::<()>()).await.unwrap_err();
    assert_eq!(
        (cancelled.kind(), cancelled.reason()),
        (Kind::Cancelled, Some(ErrorKind::Cancelled))
    );
    assert_eq!(held.status(), Status::Cancelled);
    assert!(!held.cancel().await.unwrap(), "nothing left to cancel");
    let again = served.client.invocation(held.id()).await.unwrap();
    assert_eq!(again.status(), Status::Cancelled);
    let kept = served.client.invocations().await.unwrap();
    assert!(kept.iter().any(|record| record.id == held.id()));
}

#[tokio::test]
async fn values_and_events_come_over_server_sent_events() {
    let served = serve().await;
    let bench = served.client.thing("bench").await.unwrap();
    let mut levels = bench.observe::<f64>("level").await.unwrap();
    let mut all = bench.observe_all().await.unwrap();
    let mut ticks = bench.subscribe::<i64>("ticked").await.unwrap();
    let mut events = bench.subscribe_all().await.unwrap();
    bench.write("level", 7.25).await.unwrap();
    assert_eq!(
        within(levels.until(|level| *level == 7.25)).await.unwrap(),
        7.25
    );
    let (name, value) = within(all.until(|name, _| name == "level")).await.unwrap();
    assert_eq!((name.as_str(), value), ("level", json!(7.25)));
    bench.run::<i64>("add", json!({"step": 5})).await.unwrap();
    assert_eq!(within(ticks.next()).await.unwrap(), Some(5));
    let (name, data) = within(events.until(|_, _| true)).await.unwrap();
    assert_eq!((name.as_str(), data), ("ticked", json!(5)));
    let absent = bench.observe::<i64>("faulty").await.unwrap_err();
    assert_eq!(
        absent.kind(),
        Kind::Absent,
        "a functional property isn't observable"
    );
}

#[tokio::test]
async fn the_thing_s_socket_tells_of_properties_actions_and_events() {
    let served = serve().await;
    let bench = served.client.thing("bench").await.unwrap();
    let mut socket = bench.socket().await.unwrap();
    socket.observe("level").await.unwrap();
    socket.observe_action("add").await.unwrap();
    socket.subscribe("ticked").await.unwrap();
    within(socket.settled()).await.unwrap();
    bench.write("level", 9.5).await.unwrap();
    let level = within(socket.until(|n| matches!(n, Notification::Property { .. }))).await;
    let want = Notification::Property {
        name: "level".into(),
        value: json!(9.5),
    };
    assert_eq!(level.unwrap(), want);
    bench.run::<i64>("add", ()).await.unwrap();
    let event = within(socket.until(|n| matches!(n, Notification::Event { .. }))).await;
    let Notification::Event {
        name,
        data,
        timestamp,
    } = event.unwrap()
    else {
        unreachable!()
    };
    assert_eq!((name.as_str(), data), ("ticked", json!(1)));
    assert!(timestamp.is_some());
    let action = within(socket.until(|n| matches!(n, Notification::Action { .. }))).await;
    assert!(matches!(action.unwrap(), Notification::Action { name, .. } if name == "add"));

    socket.observe("nowhere").await.unwrap();
    socket.observe("faulty").await.unwrap();
    let refused = |n: &Notification| matches!(n, Notification::Refused { .. });
    let nowhere = within(socket.until(refused)).await.unwrap();
    assert!(
        matches!(nowhere, Notification::Refused { status, name, .. } if status == "404" && name == "nowhere")
    );
    let faulty = within(socket.until(refused)).await.unwrap();
    assert!(matches!(faulty, Notification::Refused { status, .. } if status == "403"));
    socket.close().await.unwrap();
}

#[tokio::test]
async fn an_mjpeg_stream_gives_each_frame_as_it_came() {
    let served = serve().await;
    let bench = served.client.thing("bench").await.unwrap();
    let mut frames = bench.mjpeg("view").await.unwrap();
    for fill in [1_u8, 0xFF, 0x0D] {
        let mut jpeg = vec![0xFF, 0xD8];
        jpeg.extend(std::iter::repeat_n(fill, 1000));
        jpeg.extend([0xFF, 0xD9]);
        served.bench.view.add_frame(jpeg.clone()).unwrap();
        assert_eq!(
            within(frames.next()).await.unwrap().as_deref(),
            Some(&jpeg[..])
        );
    }
    let absent = bench.mjpeg("nowhere").await.unwrap_err();
    assert_eq!(absent.kind(), Kind::Absent);
}

#[tokio::test]
async fn a_binary_stream_takes_its_parameters_and_says_what_it_refuses() {
    let served = serve().await;
    let bench = served.client.thing("bench").await.unwrap();
    let mut counts = bench
        .binary("counts", Some(json!({"size": 16})))
        .await
        .unwrap();
    let sized = async {
        loop {
            let message = counts.next().await.unwrap().expect("a message");
            if message.len() == 16 {
                return message;
            }
        }
    };
    within(sized).await;
    counts.set(json!({"size": "big"})).await.unwrap();
    let refused = async {
        loop {
            match counts.next().await {
                Ok(Some(_)) => {}
                Ok(None) => panic!("the stream closed"),
                Err(e) => return e,
            }
        }
    };
    let refused = within(refused).await;
    assert_eq!(refused.kind(), Kind::Refused);
    assert!(
        refused.message().contains("invalid parameters"),
        "{refused}"
    );
    // It goes on with the parameters it had.
    assert_eq!(
        within(counts.next()).await.unwrap().map(|m| m.len()),
        Some(16)
    );
    counts.close().await.unwrap();
    assert_eq!(
        bench.binary("nowhere", None).await.unwrap_err().kind(),
        Kind::Absent
    );
}

#[tokio::test]
async fn a_route_s_problem_and_a_missing_socket_are_read_by_their_kind() {
    let served = serve().await;
    let problem = served.client.get("bench/dataset").await.unwrap_err();
    assert_eq!(
        (problem.kind(), problem.status()),
        (Kind::Refused, Some(404))
    );
    assert_eq!(problem.reason(), Some(ErrorKind::NotFound));
    assert_eq!(problem.message(), "no dataset 7");
    let socket = served.client.socket("bench/nowhere/ws").await.unwrap_err();
    assert_eq!(
        (socket.kind(), socket.status()),
        (Kind::Refused, Some(404)),
        "{socket}"
    );
    let thing = served.client.thing("nowhere").await.unwrap_err();
    assert_eq!(thing.status(), Some(404), "{thing}");
}

/// A server that answers each request with the next of `answers`, on a connection of its
/// own, which it then closes; with none left, it stops listening, and holds its last
/// connection open if `hold` says so, never answering it.
async fn canned(answers: Vec<String>, hold: bool) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    tokio::spawn(async move {
        for answer in answers {
            let (mut socket, _) = listener.accept().await.unwrap();
            head(&mut socket).await;
            socket.write_all(answer.as_bytes()).await.unwrap();
            let _ = socket.shutdown().await;
        }
        let mut held = Vec::new();
        if hold {
            loop {
                held.push(listener.accept().await.unwrap());
            }
        }
    });
    at
}

/// Reads a request's head.
async fn head(socket: &mut TcpStream) {
    let mut said = Vec::new();
    let mut byte = [0_u8; 1];
    while !said.ends_with(b"\r\n\r\n") {
        if socket.read(&mut byte).await.unwrap() == 0 {
            return;
        }
        said.push(byte[0]);
    }
}

/// An answer of `status`, its body `body` of `content_type`.
fn answer(status: &str, content_type: &str, body: &str) -> String {
    let length = body.len();
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
    )
}

/// An invocation's record, of `status`.
fn record(status: &str, output: Value) -> String {
    let record =
        json!({"id": "0192d5e2-0000-7000-8000-000000000001", "status": status, "output": output});
    answer("200 OK", "application/json", &record.to_string())
}

#[tokio::test]
async fn no_answer_is_a_network_error_and_a_late_one_the_time_limit() {
    let gone = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = gone.local_addr().unwrap();
    drop(gone);
    let refused = Client::at(at).get("things/").await.unwrap_err();
    assert_eq!(refused.kind(), Kind::Network, "{refused}");
    assert!(refused.is_transient());
    assert_eq!(refused.call(), Some("GET /api/v1/things/"));

    let silent = canned(Vec::new(), true).await;
    let limit = Duration::from_millis(200);
    let client = Client::builder(&format!("http://{silent}"))
        .time_limit(limit)
        .build()
        .unwrap();
    assert_eq!(
        client.get("things/").await.unwrap_err().kind(),
        Kind::Timeout
    );
    let stream = client
        .stream("bench/view", "multipart/x-mixed-replace")
        .await;
    assert_eq!(stream.unwrap_err().kind(), Kind::Timeout);
}

#[tokio::test]
async fn an_answer_that_won_t_do_is_the_server_s_error() {
    let description = json!({"title": "Cam", "links": [{"href": "/api/v1/cam/view", "rel": "alternate", "type": "multipart/x-mixed-replace"}]});
    let at = canned(
        vec![
            answer("200 OK", "application/json", "not JSON"),
            answer("200 OK", "application/json", &description.to_string()),
            answer("200 OK", "text/plain", "no"),
        ],
        false,
    )
    .await;
    let client = Client::at(at);
    let malformed = client
        .get_json::<Map<String, Value>>("things/")
        .await
        .unwrap_err();
    assert_eq!(malformed.kind(), Kind::Server, "{malformed}");
    assert!(malformed.message().contains("not JSON"), "{malformed}");
    let cam = client.thing("cam").await.unwrap();
    let frames = cam.mjpeg("view").await.unwrap_err();
    assert_eq!(frames.kind(), Kind::Server);
    assert!(frames.message().contains("text/plain"), "{frames}");
}

#[tokio::test]
async fn an_invocation_is_followed_through_a_hiccup_and_ends_when_it_is_gone() {
    let hiccup = canned(
        vec![
            record("running", Value::Null),
            answer("503 Service Unavailable", "text/plain", "restarting"),
            record("completed", json!(7)),
        ],
        false,
    )
    .await;
    let id = "0192d5e2-0000-7000-8000-000000000001".parse().unwrap();
    let mut invocation = Client::at(hiccup).invocation(id).await.unwrap();
    assert_eq!(within(invocation.output::<i64>()).await.unwrap(), 7);

    let gone = canned(
        vec![
            record("running", Value::Null),
            answer(
                "404 Not Found",
                "application/json",
                r#"{"detail": "Not Found"}"#,
            ),
        ],
        false,
    )
    .await;
    let mut invocation = Client::at(gone).invocation(id).await.unwrap();
    let ended = within(invocation.wait()).await.unwrap_err();
    assert_eq!((ended.kind(), ended.status()), (Kind::Refused, Some(404)));
}

#[tokio::test]
async fn a_stream_that_ends_before_what_is_waited_for_is_an_error() {
    let form = json!({"href": "/api/v1/x/level", "op": ["observeproperty"], "subprotocol": "sse"});
    let description = json!({"title": "X", "properties": {"level": {"forms": [form]}}});
    let stream = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: 1\n\n: kept alive\n\ndata: 2\n\n";
    let at = canned(
        vec![
            answer("200 OK", "application/json", &description.to_string()),
            stream.to_owned(),
            stream.to_owned(),
        ],
        false,
    )
    .await;
    let x = Client::at(at).thing("x").await.unwrap();
    let mut levels = x.observe::<i64>("level").await.unwrap();
    let ended = within(levels.until(|level| *level == 3)).await.unwrap_err();
    assert_eq!(ended.kind(), Kind::Network, "{ended}");
    assert!(ended.message().contains("ended before"), "{ended}");
    let mut events = Client::at(at).events("x/level").await.unwrap();
    let first = within(events.next()).await.unwrap().unwrap();
    assert_eq!(
        (first.event.as_str(), first.data.as_str()),
        ("message", "1")
    );
    assert_eq!(within(events.next()).await.unwrap().unwrap().data, "2");
    assert_eq!(within(events.next()).await.unwrap(), None);
}
