//! The Thing and its upload, served in process over the packages in a folder of the test's
//! own: a start is P2.09's `Extensions::open`, which plans what it would load, and a second
//! one on the same folder is the next start. Ported from Tetera's
//! `crates/tetera-api/src/extensions/tests.rs`, its server's starts these benches; the flow
//! through the real server, loading a real library, is the kit's (`tests/kit.rs`).

use super::bench::{Bench, Given, ID, Scratch, manifest, names, package, sha256, with_manifest};
use super::http::Sent;
use crate::{PACKAGES, UPLOAD_LIMIT};
use serde_json::{Value, json};
use tetera_api_core::API_PREFIX;
use tetera_api_core::error::PROBLEM_JSON;
use tetera_client::Kind;
use tetera_ext_api::core::ErrorKind;
use tetera_testkit::wait::{self, NET};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_installs_a_package_for_the_next_start() {
    let scratch = Scratch::new();
    let bench = Bench::start(&scratch).await;
    assert_eq!(
        bench.read("upload").await,
        json!({"href": "/api/v1/extensions/packages", "limit": UPLOAD_LIMIT})
    );
    assert_eq!(
        bench.upload_url().await,
        bench
            .client
            .url(&format!("{API_PREFIX}/extensions/packages"))
    );
    let bytes = package("1.2.3", "# Invert\n");
    let sha = sha256(&bytes);
    let done = bench.upload(bytes.clone()).await;
    assert_eq!(done.status, 200, "{done:?}");
    assert_eq!(done.media_type, "application/json");
    assert_eq!(
        done.json,
        json!({"id": ID, "version": "1.2.3", "sha256": sha, "changed": true})
    );
    // Received, read and removed: nothing is left of it in the incoming folder.
    assert!(scratch.incoming().is_empty(), "{:?}", scratch.incoming());
    assert_eq!(
        names(&scratch.extensions().join(ID)),
        ["1.2.3", "state.json"]
    );
    // This start loaded nothing; the next will load it.
    assert_eq!(bench.read("plan").await, json!([]));
    let installed = bench.read("installed").await;
    let parsed = tetera_ext_host::Manifest::parse(&manifest("1.2.3")).unwrap();
    assert_eq!(
        installed,
        json!([{
            "id": ID,
            "state": {"version": "1.2.3", "sha256": sha, "enabled": true, "remove": false},
            "manifest": {
                "extension": serde_json::to_value(&parsed.extension).unwrap(),
                "rust": {"library": "lib/invert.dll"},
                "python": null,
            },
            "next": {"version": "1.2.3", "does": "load", "guard": null, "why": null},
        }])
    );
    assert_eq!(
        bench.read("pending").await,
        json!([{
            "id": ID,
            "now": null,
            "next": {"version": "1.2.3", "does": "load", "guard": null, "why": null},
        }])
    );
    assert_eq!(
        bench.read("restart_needed").await,
        json!([{
            "extension": ID,
            "why": format!("{ID} 1.2.3 is installed: it loads at the next start."),
        }])
    );
    // The same package again changes nothing.
    let again = bench.upload(bytes).await;
    assert_eq!(
        (again.status, &again.json["changed"]),
        (200, &json!(false)),
        "{again:?}"
    );
    assert!(scratch.incoming().is_empty());
    bench.stop().await;

    // The next start loads it, and waits for nothing.
    let bench = Bench::start(&scratch).await;
    assert_eq!(
        bench.read("plan").await,
        json!([{"id": ID, "version": "1.2.3", "does": "load", "guard": null, "why": null}])
    );
    assert_eq!(bench.read("pending").await, json!([]));
    assert_eq!(bench.read("restart_needed").await, json!([]));
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn each_change_is_for_the_next_start_and_a_removal_happens_at_it() {
    let scratch = Scratch::new();
    let bench = Bench::start(&scratch).await;
    assert_eq!(
        bench.upload(package("1.2.3", "# Invert\n")).await.status,
        200
    );
    bench.stop().await;

    let bench = Bench::start(&scratch).await;
    let thing = bench.thing().await;
    let id = json!({"id": ID});
    let disabled: Value = thing.run("disable", &id).await.unwrap();
    assert_eq!(disabled["enabled"], false, "{disabled}");
    assert_eq!(
        bench.read("pending").await,
        json!([{
            "id": ID,
            "now": {"version": "1.2.3", "does": "load", "guard": null, "why": null},
            "next": {"version": "1.2.3", "does": "disabled", "guard": null, "why": null},
        }])
    );
    assert_eq!(
        bench.read("restart_needed").await[0]["why"],
        format!("{ID} is disabled at the next start.")
    );
    let enabled: Value = thing.run("enable", &id).await.unwrap();
    assert_eq!(enabled["enabled"], true, "{enabled}");
    assert_eq!(
        bench.read("pending").await,
        json!([]),
        "as this start has it"
    );
    let removed: Value = thing.run("remove", &id).await.unwrap();
    assert_eq!(
        removed,
        json!({"version": "1.2.3", "sha256": removed["sha256"], "enabled": true, "remove": true})
    );
    assert_eq!(bench.read("installed").await[0]["next"]["does"], "removed");
    // Until the next start, this one's is as it was.
    assert_eq!(bench.read("plan").await[0]["does"], "load");
    assert_eq!(
        bench.read("restart_needed").await[0]["why"],
        format!("{ID} is removed at the next start.")
    );
    bench.stop().await;

    // The next start removes it, and its files.
    let bench = Bench::start(&scratch).await;
    assert_eq!(
        bench.read("plan").await,
        json!([{"id": ID, "version": "1.2.3", "does": "removed", "guard": null, "why": null}])
    );
    assert!(!scratch.extensions().join(ID).exists());
    assert_eq!(bench.read("installed").await, json!([]));
    assert_eq!(
        bench.read("pending").await,
        json!([]),
        "a removal done waits for nothing"
    );
    bench.stop().await;
    let bench = Bench::start(&scratch).await;
    assert_eq!(bench.read("plan").await, json!([]));
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_package_is_the_clients_error_naming_the_guard_and_why() {
    let scratch = Scratch::new();
    let bench = Bench::start(&scratch).await;
    let refused = bench.upload(b"not a zip at all".to_vec()).await;
    assert_eq!(refused.status, 422, "{refused:?}");
    assert_eq!(refused.media_type, PROBLEM_JSON);
    assert_eq!(refused.json["status"], 422);
    assert_eq!(refused.json["guard"], "zip", "{:?}", refused.json);
    let detail = refused.json["detail"].as_str().unwrap();
    assert!(
        detail.starts_with("the package is refused by its zip guard: "),
        "{detail}"
    );
    // One the extension API excludes, by the api guard.
    let text = manifest("1.2.3").replace("^1.0.0-alpha.2", "^2");
    let refused = bench.upload(with_manifest(&text, "# Invert\n")).await;
    assert_eq!(
        (refused.status, &refused.json["guard"]),
        (422, &json!("api")),
        "{refused:?}"
    );
    let detail = refused.json["detail"].as_str().unwrap();
    assert!(detail.contains("it needs the extension API ^2"), "{detail}");
    // Nothing is left of them, and nothing is installed.
    assert!(scratch.incoming().is_empty());
    assert_eq!(bench.read("installed").await, json!([]));

    assert_eq!(
        bench.upload(package("1.2.3", "# Invert\n")).await.status,
        200
    );
    // The same version from another package: refused, by no guard.
    let conflict = bench.upload(package("1.2.3", "# Rebuilt\n")).await;
    assert_eq!(conflict.status, 422, "{conflict:?}");
    assert_eq!(conflict.json["guard"], Value::Null, "no guard refused it");
    let detail = conflict.json["detail"].as_str().unwrap();
    assert!(
        detail.contains("installed from another package"),
        "{detail}"
    );
    // A newer one replaces it; the older again is busy, as its folder is kept until the
    // next start.
    assert_eq!(
        bench.upload(package("1.3.0", "# Newer\n")).await.status,
        200
    );
    let busy = bench.upload(package("1.2.3", "# Invert\n")).await;
    assert_eq!(busy.status, 409, "{busy:?}");
    assert_eq!(busy.media_type, PROBLEM_JSON);
    assert!(scratch.incoming().is_empty());
    assert_eq!(
        bench.read("restart_needed").await[0]["why"],
        format!("{ID} 1.3.0 is installed: it loads at the next start.")
    );
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_package_past_the_limit_is_refused_and_kept_nowhere() {
    let scratch = Scratch::new();
    let bytes = package("1.2.3", "# Invert\n");
    let limit = bytes.len() as u64 - 1;
    let given = || Given {
        limit: Some(limit),
        ..Given::default()
    };
    let bench = Bench::with(&scratch, given()).await;
    assert_eq!(bench.read("upload").await["limit"], limit);
    let too_large =
        format!("the package is larger than {limit} bytes, the most an upload may hold");
    // Its length said, it is refused before a byte is written; unsaid, once it passes.
    for sent in [Sent::Whole, Sent::Chunked(1_000)] {
        let refused = bench.upload_as(bytes.clone(), sent, None).await;
        assert_eq!(refused.status, 422, "{sent:?}: {refused:?}");
        assert_eq!(refused.json["detail"], too_large.as_str(), "{sent:?}");
        assert_eq!(refused.json["guard"], Value::Null);
        assert!(scratch.incoming().is_empty(), "{sent:?}");
    }
    assert_eq!(bench.read("installed").await, json!([]));
    bench.stop().await;
    // Exactly the limit is taken, whole or in pieces.
    for sent in [Sent::Whole, Sent::Chunked(1_000)] {
        let scratch = Scratch::new();
        let bench = Bench::with(
            &scratch,
            Given {
                limit: Some(limit + 1),
                ..Given::default()
            },
        )
        .await;
        let done = bench.upload_as(bytes.clone(), sent, None).await;
        assert_eq!(done.status, 200, "{sent:?}: {done:?}");
        assert!(scratch.incoming().is_empty());
        bench.stop().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_lab_token_guards_the_upload_as_it_guards_every_route_merged() {
    let scratch = Scratch::new();
    let token = "a-token-of-the-labs";
    let given = Given {
        token: Some(token.to_owned()),
        ..Given::default()
    };
    let bench = Bench::with(&scratch, given).await;
    let bytes = package("1.2.3", "# Invert\n");
    for wrong in [None, Some("another-token")] {
        let refused = bench.upload_as(bytes.clone(), Sent::Whole, wrong).await;
        assert_eq!(refused.status, 401, "{wrong:?}: {refused:?}");
    }
    assert!(scratch.incoming().is_empty());
    assert!(!scratch.extensions().join(ID).exists(), "nothing installed");
    let done = bench.upload_as(bytes, Sent::Whole, Some(token)).await;
    assert_eq!(done.status, 200, "{done:?}");
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_extension_is_not_found() {
    let scratch = Scratch::new();
    let bench = Bench::start(&scratch).await;
    let thing = bench.thing().await;
    for action in ["enable", "disable", "remove"] {
        let failed = thing
            .run::<Value>(action, json!({"id": "org.example.none"}))
            .await
            .unwrap_err();
        assert_eq!(failed.kind(), Kind::Failed, "{action}: {failed}");
        assert_eq!(
            failed.reason(),
            Some(ErrorKind::NotFound),
            "{action}: {failed}"
        );
        assert!(
            failed
                .message()
                .contains("no extension `org.example.none` is installed"),
            "{action}: {failed}"
        );
    }
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_package_its_start_cant_load_says_why() {
    let scratch = Scratch::new();
    let bench = Bench::start(&scratch).await;
    assert_eq!(
        bench.upload(package("1.2.3", "# Invert\n")).await.status,
        200
    );
    bench.stop().await;
    // Its manifest, edited where it is installed, now excludes this Tetera's extension API.
    let folder = scratch.extensions().join(ID).join("1.2.3");
    let edited = manifest("1.2.3").replace("^1.0.0-alpha.2", "^2");
    std::fs::write(folder.join("manifest.toml"), edited).unwrap();
    let bench = Bench::start(&scratch).await;
    let plan = bench.read("plan").await;
    assert_eq!(plan[0]["does"], "refused", "{plan}");
    assert_eq!(plan[0]["guard"], "api", "{plan}");
    let why = plan[0]["why"].as_str().unwrap();
    assert!(why.contains("it needs the extension API ^2"), "{why}");
    // It would be refused again: nothing waits.
    assert_eq!(bench.read("pending").await, json!([]));
    bench.stop().await;
    // Its library gone, it fails.
    std::fs::remove_file(folder.join("lib").join("invert.dll")).unwrap();
    std::fs::write(folder.join("manifest.toml"), manifest("1.2.3")).unwrap();
    let bench = Bench::start(&scratch).await;
    let plan = bench.read("plan").await;
    assert_eq!(
        (&plan[0]["does"], &plan[0]["guard"]),
        (&json!("failed"), &Value::Null),
        "{plan}"
    );
    let why = plan[0]["why"].as_str().unwrap();
    assert!(why.starts_with("its files are missing"), "{why}");
    assert_eq!(bench.read("installed").await[0]["next"]["does"], "failed");
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_without_packages_serves_none_and_no_upload() {
    let scratch = Scratch::new();
    let given = Given {
        no_packages: true,
        ..Given::default()
    };
    let bench = Bench::with(&scratch, given).await;
    for name in ["installed", "plan", "pending", "restart_needed"] {
        assert_eq!(bench.read(name).await, json!([]), "{name}");
    }
    assert_eq!(bench.read("upload").await, Value::Null);
    let thing = bench.thing().await;
    let failed = (thing.run::<Value>("remove", json!({"id": ID})).await).unwrap_err();
    assert_eq!(failed.reason(), Some(ErrorKind::NotFound), "{failed}");
    // No route: the path is the Thing's, which has no affordance of that name.
    let answered = bench.upload(package("1.2.3", "# Invert\n")).await;
    assert_eq!(answered.status, 404, "{answered:?}");
    assert!(!scratch.extensions().exists());
    bench.stop().await;
}

/// An upload begun by hand, on a connection of its own to `at`: its request's head, saying
/// its body is `length` bytes, and `first` of them.
async fn begin(at: std::net::SocketAddr, length: usize, first: &[u8]) -> TcpStream {
    let mut stream = TcpStream::connect(at).await.unwrap();
    let head = format!(
        "POST {API_PREFIX}{PACKAGES} HTTP/1.1\r\nhost: {at}\r\ncontent-type: \
         application/octet-stream\r\ncontent-length: {length}\r\n\r\n"
    );
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.write_all(first).await.unwrap();
    stream
}

/// The status of the answer on `stream`, once its head has come, within the net.
async fn status(stream: &mut TcpStream) -> u16 {
    let reading = async {
        let mut head = Vec::new();
        let mut buffer = [0_u8; 1_024];
        while !head.windows(4).any(|w| w == b"\r\n\r\n") {
            let n = stream.read(&mut buffer).await.unwrap();
            let said = String::from_utf8_lossy(&head).into_owned();
            assert!(n > 0, "the connection closed before an answer: {said}");
            head.extend_from_slice(&buffer[..n]);
        }
        let line = String::from_utf8_lossy(&head).into_owned();
        line.split(' ').nth(1).unwrap().parse().unwrap()
    };
    wait::within("the upload's answer", NET, reading)
        .await
        .unwrap()
}

/// Waits until the incoming folder in `scratch` holds `count` files: their names.
async fn until_incoming(scratch: &Scratch, count: usize) -> Vec<String> {
    let what = format!("{count} files in the incoming folder");
    wait::until(&what, NET, || async {
        let names = scratch.incoming();
        (names.len() == count).then_some(names)
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_body_that_says_it_is_too_large_is_refused_before_it_is_read() {
    let scratch = Scratch::new();
    let limit = 1_000;
    let given = Given {
        limit: Some(limit),
        ..Given::default()
    };
    let bench = Bench::with(&scratch, given).await;
    // Nothing of the body is sent: the answer comes all the same.
    let mut stream = begin(bench.at, limit as usize + 1, &[]).await;
    assert_eq!(status(&mut stream).await, 422);
    assert!(scratch.incoming().is_empty(), "no file was made for it");
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_broken_off_leaves_nothing() {
    let scratch = Scratch::new();
    let bench = Bench::start(&scratch).await;
    let bytes = package("1.2.3", "# Invert\n");
    let stream = begin(bench.at, bytes.len(), &bytes[..bytes.len() / 2]).await;
    until_incoming(&scratch, 1).await;
    // The client goes, half its package sent.
    drop(stream);
    until_incoming(&scratch, 0).await;
    assert_eq!(bench.read("installed").await, json!([]));
    assert!(!scratch.extensions().join(ID).exists());
    bench.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_leftover_in_the_incoming_folder_is_never_written_over() {
    let scratch = Scratch::new();
    let bench = Bench::start(&scratch).await;
    // Where this start's first upload would go, as one that couldn't be removed leaves it.
    let leftover = scratch.extensions().join(".incoming").join("upload-0.tetx");
    std::fs::write(&leftover, "a leftover").unwrap();
    let done = bench.upload(package("1.2.3", "# Invert\n")).await;
    assert_eq!(done.status, 200, "{done:?}");
    assert_eq!(scratch.incoming(), ["upload-0.tetx"]);
    assert_eq!(std::fs::read_to_string(&leftover).unwrap(), "a leftover");
    bench.stop().await;
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_cant_be_removed_is_left_for_the_next_start() {
    use std::os::windows::fs::OpenOptionsExt;
    // Windows' `FILE_SHARE_READ` and `FILE_SHARE_WRITE`, without `FILE_SHARE_DELETE`.
    const SHARE_ALL_BUT_DELETE: u32 = 0x1 | 0x2;
    let scratch = Scratch::new();
    let bench = Bench::start(&scratch).await;
    let bytes = package("1.2.3", "# Invert\n");
    let half = bytes.len() / 2;
    let mut stream = begin(bench.at, bytes.len(), &bytes[..half]).await;
    let names = until_incoming(&scratch, 1).await;
    // Held open, as a scanner may hold a new file, without sharing its deletion.
    let path = scratch.extensions().join(".incoming").join(&names[0]);
    let held = (std::fs::OpenOptions::new().read(true))
        .share_mode(SHARE_ALL_BUT_DELETE)
        .open(&path)
        .unwrap();
    stream.write_all(&bytes[half..]).await.unwrap();
    assert_eq!(status(&mut stream).await, 200, "installed all the same");
    assert_eq!(scratch.incoming(), names, "left for the next start");
    drop(held);
    bench.stop().await;
    // The next start empties the incoming folder, and loads the package.
    let bench = Bench::start(&scratch).await;
    assert!(scratch.incoming().is_empty());
    assert_eq!(bench.read("plan").await[0]["does"], "load");
    bench.stop().await;
}
