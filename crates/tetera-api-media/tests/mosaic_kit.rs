//! Through the test kit (P1.16): the workspace's own server serves the live mosaics' routes
//! on an instrument with no camera and on the simulated one, as `things` serves them (P4.00).
//! A scan its data root held when it started, finished, has no live mosaic, and says why; nor
//! has what isn't a scan, or a dataset.
//!
//! A scan the server itself writes, and its mosaic growing at the route, wait for a workflow
//! that writes one with its camera–stage mapping (docs/notes/P4.05.md).

use std::sync::{Arc, Mutex};
use tetera_client::Client;
use tetera_ext_api::core::frame::HostAllocator;
use tetera_ext_api::core::{
    Affine2, Clock, FrameLayout, FramePool, Id, PixelFormat, StagePos, SystemClock, Um,
};
use tetera_ext_api::data::record::Site;
use tetera_ext_api::data::{Dataset, DatasetKind, DatasetSpec, FrameRecord, FrameShape, Place};
use tetera_testkit::{DataRoot, Server};

/// A scan of one frame, written and finished in `root`'s store before the server starts, and a
/// capture begun there: their IDs.
fn seeded(root: &DataRoot) -> tetera_ext_api::core::Result<(Id<Dataset>, Id<Dataset>)> {
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let store = tetera_store::open(&root.datasets(), clock)?;
    let project = store.ensure_project("Seeded")?;
    let shape = FrameShape::new(PixelFormat::Rgb8, 64, 48)?;
    let mut spec = DatasetSpec::new("scan", DatasetKind::Scan).with_shape(shape);
    spec.camera_to_stage = Some(Affine2::new(-0.25, 0.0, 0.0, 0.0, -0.25, 0.0));
    let mut scan = store.begin(project.id, spec)?;
    let layout = FrameLayout::new(PixelFormat::Rgb8, 64, 48)?;
    let pool = FramePool::new(layout, 1, &HostAllocator)?;
    let mut frame = pool
        .take()
        .map_err(|e| tetera_ext_api::core::Error::internal(e.to_string()))?;
    frame.data_mut().fill(120);
    let record = FrameRecord {
        stage: Some(StagePos::new(Um(100.0), Um(100.0), Um(0.0))),
        place: Place {
            site: Some(Site {
                index: 0,
                column: None,
                row: None,
            }),
            ..Place::default()
        },
        ..FrameRecord::default()
    };
    scan.write(&frame.freeze(), record)?;
    let scan = scan.finish()?.id;
    let capture = store.begin(project.id, DatasetSpec::new("snap", DatasetKind::Capture))?;
    Ok((scan, capture.id()))
}

/// `reference` refused as not found: what it said.
async fn not_found(client: &Client, reference: &str) -> String {
    let refused = client.get(reference).await.unwrap_err();
    assert_eq!(refused.status(), Some(404), "{reference}: {refused}");
    refused.message().to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_routes_are_served_with_no_camera_or_the_simulated_one_and_say_what_has_no_mosaic() {
    for simulated in [false, true] {
        let ids = Arc::new(Mutex::new(None));
        let into = ids.clone();
        let name = if simulated {
            "mosaics-simulated"
        } else {
            "mosaics-bare"
        };
        let builder = Server::builder().named(name).seed(move |root| {
            *into.lock().unwrap() = Some(seeded(root)?);
            Ok(())
        });
        let builder = if simulated {
            builder.simulated()
        } else {
            builder
        };
        let server = builder.start_async().await.unwrap();
        let client = server.client();
        let things = client.things().await.unwrap();
        assert_eq!(things.contains_key("preview"), simulated, "{things:?}");
        let (scan, capture) = ids.lock().unwrap().expect("the seed ran");
        // Finished before the server started: never followed, so not among the last kept.
        let said = not_found(&client, &format!("mosaics/{scan}")).await;
        assert!(
            said.contains("has finished, and isn't among the last 4"),
            "{said}"
        );
        // The capture was being written when its store closed: incomplete now, and no scan.
        let said = not_found(&client, &format!("mosaics/{capture}/tiles")).await;
        assert!(said.contains("is a capture, not a scan"), "{said}");
        let nowhere: Id<Dataset> = Id::new();
        let said = not_found(&client, &format!("mosaics/{nowhere}")).await;
        assert!(said.contains(&nowhere.to_string()), "{said}");
        let said = not_found(&client, "mosaics/not-an-id").await;
        assert!(said.contains("there's no dataset `not-an-id`"), "{said}");
    }
}
