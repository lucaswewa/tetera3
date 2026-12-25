//! The host's end of a channel, against a worker's end of the test's own over pipes: framing,
//! questions each way, and every way a channel breaks.

use crate::channel::{self, Broken, Channel, Failed, MAX_MESSAGE, Message};
use serde_json::{Map, Value, json};
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::thread;
use tetera_core::{Error, ErrorKind};
use tetera_node_api::node::pointer_of;

/// A worker's end of a channel: what it reads of the host's, and what it writes to it.
struct Worker {
    reader: PipeReader,
    writer: Option<PipeWriter>,
}

impl Worker {
    /// Sends `message`, framed.
    fn send(&mut self, message: Value) {
        let text = serde_json::to_vec(&message).unwrap();
        self.raw(&(text.len() as u32).to_le_bytes());
        self.raw(&text);
    }

    /// Sends `bytes` as they are.
    fn raw(&mut self, bytes: &[u8]) {
        let writer = self.writer.as_mut().expect("the worker's end is open");
        writer.write_all(bytes).unwrap();
        writer.flush().unwrap();
    }

    /// The next message the host sent.
    fn hear(&mut self) -> Message {
        channel::read(&mut self.reader).expect("a message from the host")
    }

    /// Closes the worker's end, as a worker that ends does.
    fn close(&mut self) {
        self.writer = None;
    }
}

/// A channel, and the worker's end of it.
fn pair() -> (Channel, Worker) {
    let (to_worker, from_host) = io::pipe().unwrap();
    let (to_host, from_worker) = io::pipe().unwrap();
    let channel = Channel::new(to_host, from_host).unwrap();
    let worker = Worker {
        reader: to_worker,
        writer: Some(from_worker),
    };
    (channel, worker)
}

/// What the host answers no question with: none is expected.
fn none(question: &Message) -> Result<Value, Error> {
    panic!("no question was expected, and the worker asked {question:?}")
}

/// `fields` as a message's fields.
fn fields(fields: Value) -> Map<String, Value> {
    match fields {
        Value::Object(fields) => fields,
        other => panic!("{other} isn't an object"),
    }
}

#[test]
fn the_host_frames_each_message_as_its_little_endian_length_then_json() {
    let (mut channel, mut worker) = pair();
    let asking = thread::spawn(move || {
        let answer = channel.ask("ping", Map::new(), &mut none);
        (channel, answer)
    });
    let mut length = [0_u8; 4];
    worker.reader.read_exact(&mut length).unwrap();
    let mut body = vec![0_u8; u32::from_le_bytes(length) as usize];
    worker.reader.read_exact(&mut body).unwrap();
    let sent: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(sent, json!({ "id": 1, "type": "ping" }));
    worker.send(json!({ "id": 1, "type": "done", "value": null }));
    let (_, answer) = asking.join().unwrap();
    assert_eq!(answer.unwrap(), Value::Null);
}

#[test]
fn questions_are_numbered_and_the_workers_own_are_answered_meanwhile() {
    let (mut channel, mut worker) = pair();
    let worker = thread::spawn(move || {
        let first = worker.hear();
        assert_eq!((first.id, first.kind.as_str()), (1, "run"));
        assert_eq!(first.fields["node"], json!("fixture.add"));
        // Its own questions, numbered from 1 too, before it answers.
        worker.send(json!({ "id": 1, "type": "output", "index": 0 }));
        let answer = worker.hear();
        assert_eq!((answer.id, answer.kind.as_str()), (1, "done"));
        assert_eq!(answer.fields["value"], json!({ "given": 0 }));
        worker.send(json!({ "id": 2, "type": "output", "index": 9 }));
        let refused = worker.hear();
        assert_eq!((refused.id, refused.kind.as_str()), (2, "error"));
        assert_eq!(refused.fields["kind"], json!("invalid_argument"));
        assert_eq!(refused.fields["message"], json!("there is no output 9"));
        worker.send(json!({ "id": 1, "type": "done", "value": { "outputs": [] } }));
        let second = worker.hear();
        assert_eq!((second.id, second.kind.as_str()), (2, "ping"));
        worker.send(json!({ "id": 2, "type": "done" }));
    });
    let mut theirs = |question: &Message| match question.fields["index"].as_u64() {
        Some(0) => Ok(json!({ "given": 0 })),
        _ => Err(Error::invalid_argument("there is no output 9")),
    };
    let asked = channel.ask("run", fields(json!({ "node": "fixture.add" })), &mut theirs);
    assert_eq!(asked.unwrap(), json!({ "outputs": [] }));
    // A `done` without a value is null.
    assert_eq!(
        channel.ask("ping", Map::new(), &mut none).unwrap(),
        Value::Null
    );
    worker.join().unwrap();
}

#[test]
fn an_error_answer_keeps_its_kind_its_words_and_where_in_the_parameters() {
    let (mut channel, mut worker) = pair();
    let worker = thread::spawn(move || {
        for answer in [
            json!({ "kind": "invalid_argument", "message": "13 is unlucky", "at": "/level" }),
            json!({ "kind": "busy", "message": "every camera is in use", "at": "/x" }),
            json!({ "kind": "a kind there is none of", "message": "odd" }),
            json!({}),
        ] {
            let question = worker.hear();
            let mut message = json!({ "id": question.id, "type": "error" });
            message.as_object_mut().unwrap().extend(fields(answer));
            worker.send(message);
        }
    });
    let mut ask = || match channel.ask("run", Map::new(), &mut none) {
        Err(Failed::Answer(e)) => e,
        other => panic!("{other:?}"),
    };
    let e = ask();
    assert_eq!(
        (e.kind(), e.message()),
        (ErrorKind::InvalidArgument, "13 is unlucky")
    );
    assert_eq!(pointer_of(&e), Some("/level"));
    // Only parameters that won't do are placed.
    let e = ask();
    assert_eq!(
        (e.kind(), e.message()),
        (ErrorKind::Busy, "every camera is in use")
    );
    assert_eq!(pointer_of(&e), None);
    let e = ask();
    assert_eq!((e.kind(), e.message()), (ErrorKind::Internal, "odd"));
    let e = ask();
    assert_eq!(
        (e.kind(), e.message()),
        (ErrorKind::Internal, "it said nothing of why")
    );
    worker.join().unwrap();
}

/// What breaking `channel` with what the worker does in `breaks` gives, the channel no use
/// afterwards. The worker's end closes after it, as a worker's does once it has broken the
/// channel: a host that read on would find the channel closed, or a message cut short, and
/// never wait for bytes that don't come.
fn broken(breaks: impl FnOnce(&mut Worker) + Send + 'static) -> Broken {
    let (mut channel, mut worker) = pair();
    let worker = thread::spawn(move || {
        let _ = worker.hear();
        breaks(&mut worker);
        worker.close();
        worker
    });
    let Err(Failed::Broken(broken)) = channel.ask("run", Map::new(), &mut none) else {
        panic!("the channel isn't broken");
    };
    let _worker = worker.join().unwrap();
    // Nothing more is sent or heard.
    let Err(Failed::Broken(again)) = channel.ask("ping", Map::new(), &mut none) else {
        panic!("the channel is used after it broke");
    };
    assert_eq!(again, broken);
    broken
}

#[test]
fn the_workers_last_word_breaks_the_channel() {
    let why = broken(|worker| {
        let last = "what came isn't a message";
        worker
            .send(json!({ "id": 0, "type": "error", "kind": "invalid_argument", "message": last }));
    });
    assert_eq!(
        why,
        Broken::Protocol("the worker says: what came isn't a message".into())
    );
}

#[test]
fn an_answer_under_another_id_breaks_the_channel() {
    let why = broken(|worker| worker.send(json!({ "id": 7, "type": "done", "value": 1 })));
    assert_eq!(
        why,
        Broken::Protocol("`done` came under id 7, when question 1 was asked".into())
    );
    let why = broken(|worker| worker.send(json!({ "id": 2, "type": "error" })));
    assert_eq!(
        why,
        Broken::Protocol("`error` came under id 2, when question 1 was asked".into())
    );
}

#[test]
fn a_worker_that_closes_its_end_has_closed_the_channel_and_one_cut_short_has_broken_it() {
    assert_eq!(broken(Worker::close), Broken::Closed);
    let cut = broken(|worker| {
        worker.raw(&10_u32.to_le_bytes());
        worker.raw(b"{\"id\"");
        worker.close();
    });
    assert_eq!(cut, Broken::Protocol("a message cut short".into()));
    let length = broken(|worker| {
        worker.raw(&[1, 0]);
        worker.close();
    });
    assert_eq!(length, Broken::Protocol("a message cut short".into()));
}

#[test]
fn what_isnt_a_message_breaks_the_channel() {
    let not = Broken::Protocol("what came isn't a message: an object with an id and a type".into());
    for body in [
        json!([1, "done"]),
        json!({ "type": "done" }),
        json!({ "id": -1, "type": "done" }),
        json!({ "id": 1.5, "type": "done" }),
        json!({ "id": "1", "type": "done" }),
        json!({ "id": 1 }),
        json!({ "id": 1, "type": 2 }),
    ] {
        let text = serde_json::to_vec(&body).unwrap();
        assert_eq!(channel::parse(&text), Err(not.clone()), "{body}");
    }
    let Err(Broken::Protocol(why)) = channel::parse(b"{\"id\": 1, \"type\": \"do") else {
        panic!("taken");
    };
    assert!(why.starts_with("what came isn't UTF-8 JSON: "), "{why}");
    let Err(Broken::Protocol(why)) = channel::parse(b"{\"id\": 1, \"type\": \"\xff\"}") else {
        panic!("taken");
    };
    assert!(why.starts_with("what came isn't UTF-8 JSON: "), "{why}");
    let parsed = channel::parse(br#"{"id": 0, "type": "error", "message": "x"}"#).unwrap();
    assert_eq!((parsed.id, parsed.kind.as_str()), (0, "error"));
    assert_eq!(parsed.text("message"), Some("x"));
    // A length past the most, before anything more is read.
    let too_long = broken(|worker| worker.raw(&(MAX_MESSAGE as u32 + 1).to_le_bytes()));
    assert_eq!(
        too_long,
        Broken::Protocol(format!(
            "a message of {} bytes is longer than {MAX_MESSAGE}",
            MAX_MESSAGE + 1
        ))
    );
}

#[test]
fn a_question_too_long_is_never_sent_and_the_channel_goes_on() {
    let (mut channel, mut worker) = pair();
    let long = "x".repeat(MAX_MESSAGE);
    let asked = channel.ask("run", fields(json!({ "node": long })), &mut none);
    let Err(Failed::TooLong(n)) = asked else {
        panic!("{asked:?}");
    };
    assert!(n > MAX_MESSAGE);
    let worker = thread::spawn(move || {
        let question = worker.hear();
        assert_eq!((question.id, question.kind.as_str()), (2, "ping"));
        worker.send(json!({ "id": 2, "type": "done" }));
    });
    assert_eq!(
        channel.ask("ping", Map::new(), &mut none).unwrap(),
        Value::Null
    );
    worker.join().unwrap();
}

#[test]
fn an_answer_of_the_hosts_too_long_is_sent_as_an_error() {
    let (mut channel, mut worker) = pair();
    let worker = thread::spawn(move || {
        let _ = worker.hear();
        worker.send(json!({ "id": 1, "type": "output", "index": 0 }));
        let answer = worker.hear();
        assert_eq!((answer.id, answer.kind.as_str()), (1, "error"));
        assert_eq!(answer.fields["kind"], json!("internal"));
        let message = answer.fields["message"].as_str().unwrap();
        assert!(message.starts_with("the host's answer of "), "{message}");
        assert!(
            message.ends_with(" bytes is longer than a message may be"),
            "{message}"
        );
        worker.send(json!({ "id": 1, "type": "done", "value": 3 }));
    });
    let mut theirs = |_: &Message| Ok(json!("x".repeat(MAX_MESSAGE)));
    assert_eq!(
        channel.ask("run", Map::new(), &mut theirs).unwrap(),
        json!(3)
    );
    worker.join().unwrap();
}

#[test]
fn a_worker_that_cant_be_written_to_breaks_the_channel_and_a_closed_channel_sends_nothing() {
    let (mut channel, worker) = pair();
    drop(worker);
    let Err(Failed::Broken(Broken::Io(why))) = channel.ask("ping", Map::new(), &mut none) else {
        panic!("written to");
    };
    assert!(why.starts_with("the worker can't be written to: "), "{why}");
    let (mut channel, _worker) = pair();
    channel.close();
    let Err(Failed::Broken(broken)) = channel.ask("ping", Map::new(), &mut none) else {
        panic!("written to");
    };
    assert_eq!(broken, Broken::Io("the host closed it".into()));
}

#[test]
fn what_the_host_hears_first_is_the_workers_first_message() {
    let (mut channel, mut worker) = pair();
    worker.send(json!({ "id": 1, "type": "hello", "protocol": 1, "module": "kinds" }));
    worker.close();
    let hello = channel.hear().unwrap();
    assert_eq!((hello.id, hello.kind.as_str()), (1, "hello"));
    assert_eq!(hello.text("module"), Some("kinds"));
    assert_eq!(hello.text("protocol"), None);
    assert_eq!(channel.hear(), Err(Broken::Closed));
    assert_eq!(channel.hear(), Err(Broken::Closed));
    // Nothing is sent once the worker has closed its end.
    assert_eq!(channel.answer(1, Ok(Value::Null)), Err(Broken::Closed));
    assert_eq!(Broken::Closed.to_string(), "it closed the channel");
    assert_eq!(
        Broken::Protocol("x".into()).to_string(),
        "the channel broke: x"
    );
    assert_eq!(
        Broken::Io("x".into()).to_string(),
        "the channel can't be used: x"
    );
}
