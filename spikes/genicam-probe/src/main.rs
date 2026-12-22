//! `genicam-probe`: the spike's runs, from the command line. `genicam-probe help` says
//! how; `spikes/genicam-probe/README.md` gives the runs P0.05 made.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use genicam_probe::measure::{self, HEADER};
use genicam_probe::pylon::{Pylon, PylonCamera};
use genicam_probe::vimba::{self, VimbaX};
use genicam_probe::{Camera, Kind, probe};

const USAGE: &str = "\
genicam-probe <pylon|vimba> [--camera ID] [--tl FILE] <command> [options]

  list                 the SDK: its library, version, transport layers and cameras
  features [--all]     the HAL's features as a table; --all lists every feature too
  grab [--seconds S] [--format F]... [--full]   grab and measure, in each format given,
                       at the largest size the camera takes with --full
  checks               automatic Once, the software trigger, rates, live changes, ROI, binning
  colours              a frame in each Bayer and RGB format, saved and compared
  image                whether the camera shows our image instead of its test pattern
  share                whether a second opener gets the camera: here, in another process,
                       and after a holder is killed
  faults               pylon: frames failed on purpose, and the emulator's unplugging
  try-open, hold       share's child processes

  --camera ID   pylon's serial number, or Vimba X's camera id; the first simulated if not
  --tl FILE     Vimba X: start with this transport layer, not VmbC.xml's
  --out DIR     where frames are saved (target\\probe by default)
  --set N=V     sets the feature N to V once the camera is open, before the command

pylon's emulator needs PYLON_CAMEMU in the environment, such as 2 cameras.";

#[derive(Debug)]
struct Options {
    sdk: String,
    command: String,
    camera: Option<String>,
    transport: Option<PathBuf>,
    seconds: u64,
    formats: Vec<String>,
    settings: Vec<(String, String)>,
    all: bool,
    full: bool,
    out: PathBuf,
}

fn parse(args: &[String]) -> Result<Options, String> {
    let mut options = Options {
        sdk: String::new(),
        command: String::new(),
        camera: None,
        transport: None,
        seconds: 30,
        formats: Vec::new(),
        settings: Vec::new(),
        all: false,
        full: false,
        out: PathBuf::from(r"target\probe"),
    };
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut value = || args.next().cloned().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--camera" => options.camera = Some(value()?),
            "--tl" => options.transport = Some(PathBuf::from(value()?)),
            "--seconds" => {
                options.seconds = value()?.parse().map_err(|e| format!("--seconds: {e}"))?
            }
            "--format" => options.formats.push(value()?),
            "--set" => {
                let setting = value()?;
                let (name, value) = setting.split_once('=').ok_or("--set takes NAME=VALUE")?;
                options.settings.push((name.to_owned(), value.to_owned()));
            }
            "--out" => options.out = PathBuf::from(value()?),
            "--all" => options.all = true,
            "--full" => options.full = true,
            "pylon" | "vimba" if options.sdk.is_empty() => options.sdk = arg.clone(),
            other if !other.starts_with('-') && options.command.is_empty() => {
                options.command = other.to_owned()
            }
            other => return Err(format!("what is {other}?\n\n{USAGE}")),
        }
    }
    if options.sdk.is_empty() || options.command.is_empty() {
        return Err(USAGE.to_owned());
    }
    Ok(options)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse(&args).and_then(|options| run(&options)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("genicam-probe: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What keeps an SDK loaded and started while its camera is open.
enum Sdk {
    Pylon(Arc<Pylon>),
    Vimba(Arc<vimba::Session>),
}

fn load(options: &Options) -> Result<Sdk, String> {
    let error = |e: genicam_probe::SdkError| e.to_string();
    match options.sdk.as_str() {
        "pylon" => {
            let pylon = Pylon::load().map_err(error)?;
            pylon.emulator().map_err(error)?;
            Ok(Sdk::Pylon(pylon))
        }
        _ => {
            let vimba = VimbaX::load().map_err(error)?;
            let session = vimba.start(options.transport.as_deref()).map_err(error)?;
            session.simulator().map_err(error)?;
            Ok(Sdk::Vimba(session))
        }
    }
}

fn open(sdk: &Sdk, id: Option<&str>) -> Result<Box<dyn Camera>, String> {
    let camera: Box<dyn Camera> = match sdk {
        Sdk::Pylon(pylon) => Box::new(open_pylon(pylon, id)?),
        Sdk::Vimba(session) => Box::new(session.open(id).map_err(|e| e.to_string())?),
    };
    Ok(camera)
}

/// The camera named, or the first emulated one: never a real camera unless it's named.
fn open_pylon(pylon: &Arc<Pylon>, id: Option<&str>) -> Result<PylonCamera, String> {
    let serial = match id {
        Some(id) => id.to_owned(),
        None => (pylon.cameras().map_err(|e| e.to_string())?.into_iter())
            .find(|info| info.transport == genicam_probe::pylon::EMULATOR_CLASS)
            .map(|info| info.serial)
            .ok_or("pylon found no emulated camera")?,
    };
    pylon.open(Some(&serial)).map_err(|e| e.to_string())
}

fn run(options: &Options) -> Result<(), String> {
    let id = options.camera.as_deref();
    match options.command.as_str() {
        "list" => list(options),
        "try-open" => {
            let outcome = load(options).and_then(|sdk| try_open(&sdk, id));
            println!(
                "{}",
                outcome.unwrap_or_else(|error| format!("refused: {error}"))
            );
            Ok(())
        }
        "hold" => hold(options),
        "share" => share(options),
        "faults" if options.sdk == "pylon" => pylon_faults(options),
        "image" if options.sdk == "vimba" => vimba_image(options),
        command => {
            let sdk = load(options)?;
            let camera = open(&sdk, id)?;
            let info = camera.info();
            println!(
                "{} {}, serial {}, {}, through {}\n",
                options.sdk, info.model, info.serial, info.name, info.transport
            );
            let e = |e: genicam_probe::SdkError| e.to_string();
            for (name, value) in &options.settings {
                camera.set(name, value).map_err(e)?;
                println!("`{name}` set to {value}\n");
            }
            match command {
                "features" => {
                    println!(
                        "{}",
                        probe::feature_table(camera.as_ref(), probe::HAL).map_err(e)?
                    );
                    if options.all {
                        println!("{}", probe::every_feature(camera.as_ref()).map_err(e)?);
                    }
                    Ok(())
                }
                "grab" => grab(options, camera.as_ref()),
                "checks" => {
                    println!("{}", probe::checks(camera.as_ref()).map_err(e)?);
                    Ok(())
                }
                "colours" => colours(options, camera.as_ref()),
                "image" => pylon_image(options, camera.as_ref()),
                other => Err(format!("no command {other}\n\n{USAGE}")),
            }
        }
    }
}

fn list(options: &Options) -> Result<(), String> {
    let e = |e: genicam_probe::SdkError| e.to_string();
    let cameras = match options.sdk.as_str() {
        "pylon" => {
            let pylon = Pylon::load().map_err(e)?;
            let version = pylon.version().unwrap_or("unread".into());
            println!("pylon at {}, version {version}", pylon.path().display());
            match pylon.emulator() {
                Ok(count) => println!("emulator: PYLON_CAMEMU asks for {count}"),
                Err(error) => println!("emulator: {error}"),
            }
            pylon.cameras().map_err(e)?
        }
        _ => {
            let vimba = VimbaX::load().map_err(e)?;
            let (api, file) = vimba.version().map_err(e)?;
            let file = file.unwrap_or("unread".into());
            println!(
                "Vimba X at {}, API {api}, DLL {file}",
                vimba.path().display()
            );
            let session = vimba.start(options.transport.as_deref()).map_err(e)?;
            for t in session.transports().map_err(e)? {
                println!(
                    "transport layer: {} {} by {}, {}",
                    t.name, t.version, t.vendor, t.path
                );
            }
            if let Err(error) = session.simulator() {
                println!("simulator: {error}");
            }
            session.cameras().map_err(e)?
        }
    };
    println!("{} cameras:", cameras.len());
    for c in cameras {
        println!(
            "  {}: {}, serial {}, {:?}, through {}",
            c.id, c.model, c.serial, c.name, c.transport
        );
    }
    Ok(())
}

/// The other builds running beside the probe: rustc's, cargo's and the linker's processes.
fn builds() -> String {
    let count = |image: &str| {
        let filter = format!("IMAGENAME eq {image}");
        let out = Command::new("tasklist")
            .args(["/FI", &filter, "/NH", "/FO", "CSV"])
            .output();
        let out = out
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        out.lines().filter(|line| line.starts_with('"')).count()
    };
    let (rustc, cargo, link) = (count("rustc.exe"), count("cargo.exe"), count("link.exe"));
    format!("rustc ×{rustc}, cargo ×{cargo}, link ×{link}")
}

fn grab(options: &Options, camera: &dyn Camera) -> Result<(), String> {
    let e = |e: genicam_probe::SdkError| e.to_string();
    let formats = match options.formats.is_empty() {
        true => vec![camera.get("PixelFormat").map_err(e)?],
        false => options.formats.clone(),
    };
    let size = (
        camera.get("Width").map_err(e)?,
        camera.get("Height").map_err(e)?,
    );
    println!("{HEADER}");
    for format in &formats {
        camera.set("PixelFormat", format).map_err(e)?;
        if options.full {
            largest(camera).map_err(e)?;
        }
        let payload = camera.get("PayloadSize").unwrap_or_default();
        let before = builds();
        let time = Duration::from_secs(options.seconds);
        let (summary, _) = probe::grab_for(camera, time, 8, 0).map_err(e)?;
        let after = builds();
        println!("{}", summary.row(format));
        let packed = (summary.shapes.iter())
            .map(|(w, h, code)| genicam_probe::row_bytes(*code, *w) * *h as usize)
            .map(|bytes| bytes.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        eprintln!(
            "  {format}: PayloadSize {payload}, unpadded frame {packed} bytes; first frame after \
             {:.0} ms; camera's ticks between frames {:?}, first and last {:?}; {} frames \
             unnumbered, {} out of order; builds beside it: {before} before, {after} after",
            summary.first_ms.unwrap_or(f64::NAN),
            summary.stamp_ticks,
            summary.stamps,
            summary.unnumbered,
            summary.out_of_order
        );
    }
    camera.set("Width", &size.0).map_err(e)?;
    camera.set("Height", &size.1).map_err(e)?;
    Ok(())
}

/// Sets the offsets to 0 and the size to the largest the camera takes.
fn largest(camera: &dyn Camera) -> Result<(), genicam_probe::SdkError> {
    for offset in ["OffsetX", "OffsetY"] {
        camera.set(offset, "0")?;
    }
    for name in ["Width", "Height"] {
        if let Some(genicam_probe::Feature {
            kind: Kind::Integer { max, .. },
            ..
        }) = camera.feature(name)?
        {
            camera.set(name, &max.to_string())?;
        }
    }
    Ok(())
}

fn colours(options: &Options, camera: &dyn Camera) -> Result<(), String> {
    let e = |e: genicam_probe::SdkError| e.to_string();
    let Some(format) = camera.feature("PixelFormat").map_err(e)? else {
        return Err("no PixelFormat".into());
    };
    let Kind::Enumeration { choices } = format.kind else {
        return Err("PixelFormat isn't an enumeration".into());
    };
    let before = format.value.unwrap_or_default();
    let shown = |c: &&String| {
        (c.ends_with('8') || c.ends_with("8Packed"))
            && ["Bayer", "RGB", "BGR", "Mono"]
                .iter()
                .any(|p| c.starts_with(p))
    };
    let name = camera.info().id.replace([':', '\\', '/'], "_");
    println!("| Format | Mean colour of each eighth, left to right |\n|---|---|");
    for choice in choices.iter().filter(shown) {
        let Some(image) = probe::snap(camera, choice).map_err(e)? else {
            println!("| {choice} | no frame |");
            continue;
        };
        let path = options
            .out
            .join(format!("{}-{name}-{choice}.bmp", options.sdk));
        probe::write_bmp(&path, &image).map_err(|e| e.to_string())?;
        let bands = measure::bands(image.0, image.1, &image.2, 8);
        let bands: Vec<String> = bands
            .iter()
            .map(|[r, g, b]| format!("{r} {g} {b}"))
            .collect();
        println!("| {choice} | {} |", bands.join(" · "));
        eprintln!("  saved {}", path.display());
    }
    camera.set("PixelFormat", &before).map_err(e)?;
    Ok(())
}

/// pylon's emulator: our image through `ImageFilename` and `ImageFileMode`.
fn pylon_image(options: &Options, camera: &dyn Camera) -> Result<(), String> {
    let e = |e: genicam_probe::SdkError| e.to_string();
    for name in ["ImageFilename", "ImageFileMode", "TestImageSelector"] {
        if camera.feature(name).map_err(e)?.is_none() {
            return Err(format!("the camera has no {name}"));
        }
    }
    let width: u32 = camera
        .get("Width")
        .map_err(e)?
        .parse()
        .map_err(|_| "a width")?;
    let height: u32 = camera
        .get("Height")
        .map_err(e)?
        .parse()
        .map_err(|_| "a height")?;
    let ours = probe::our_image(width, height);
    let path = std::path::absolute(options.out.join("ours.bmp")).map_err(|e| e.to_string())?;
    probe::write_bmp(&path, &ours).map_err(|e| e.to_string())?;
    let test_image = camera.get("TestImageSelector").map_err(e)?;
    let steps = [
        ("ImageFilename", path.display().to_string()),
        ("ImageFileMode", "On".to_owned()),
        ("TestImageSelector", "Off".to_owned()),
    ];
    for (name, value) in &steps {
        match camera.set(name, value) {
            Ok(()) => println!("- `{name}` = {value}: taken"),
            Err(error) => println!("- `{name}` = {value}: refused ({error})"),
        }
    }
    report_image(options, camera, &ours)?;
    let _ = camera.set("ImageFileMode", "Off");
    let _ = camera.set("TestImageSelector", &test_image);
    Ok(())
}

/// Grabs a frame in each mono and colour format offered, saves it, and compares its
/// eighths with our image's.
fn report_image(
    options: &Options,
    camera: &dyn Camera,
    ours: &(u32, u32, Vec<u8>),
) -> Result<(), String> {
    let e = |e: genicam_probe::SdkError| e.to_string();
    let expected = measure::bands(ours.0, ours.1, &ours.2, 8);
    let expected: Vec<String> = expected
        .iter()
        .map(|[r, g, b]| format!("{r} {g} {b}"))
        .collect();
    println!("\n| Frame | Size | Mean colour of each eighth, left to right |\n|---|---|---|");
    println!(
        "| Ours | {} × {} | {} |",
        ours.0,
        ours.1,
        expected.join(" · ")
    );
    let formats = match camera.feature("PixelFormat").map_err(e)?.map(|f| f.kind) {
        Some(Kind::Enumeration { choices }) => choices,
        _ => Vec::new(),
    };
    let wanted = [
        "Mono8",
        "BayerRG8",
        "BayerGR8",
        "BayerGB8",
        "BayerBG8",
        "RGB8",
        "BGR8",
        "RGB8Packed",
        "BGR8Packed",
    ];
    for format in formats.iter().filter(|f| wanted.contains(&f.as_str())) {
        let Some(image) = probe::snap(camera, format).map_err(e)? else {
            println!("| {format} | no frame | |");
            continue;
        };
        let path = options
            .out
            .join(format!("{}-ours-{format}.bmp", options.sdk));
        probe::write_bmp(&path, &image).map_err(|e| e.to_string())?;
        let bands = measure::bands(image.0, image.1, &image.2, 8);
        let bands: Vec<String> = bands
            .iter()
            .map(|[r, g, b]| format!("{r} {g} {b}"))
            .collect();
        println!(
            "| {format} | {} × {} | {} |",
            image.0,
            image.1,
            bands.join(" · ")
        );
        eprintln!("  saved {}", path.display());
    }
    Ok(())
}

/// Vimba X's simulator: our image through a copy of its transport layer whose camera
/// streams it (`CustomImagesPath`), leaving Vimba X's own settings as they are.
fn vimba_image(options: &Options) -> Result<(), String> {
    let e = |e: genicam_probe::SdkError| e.to_string();
    let vimba = VimbaX::load().map_err(e)?;
    let folder = std::path::absolute(options.out.join("simulator")).map_err(|e| e.to_string())?;
    let ours = probe::our_image(640, 480);
    let image = folder.join("ours.bmp");
    probe::write_bmp(&image, &ours).map_err(|e| e.to_string())?;
    let cameras = format!(
        "        <Camera name=\"Ours\" preset=\"G1-510c\"><CustomImagesPath>{}</CustomImagesPath></Camera>\n        \
         <Camera name=\"OursMono\" preset=\"G1-040m\"><CustomImagesPath>{}</CustomImagesPath></Camera>",
        image.display(),
        image.display()
    );
    let cti =
        vimba::simulator_copy(&vimba.home(), &folder, &cameras, true).map_err(|e| e.to_string())?;
    println!(
        "- a copy of the simulator at {}, its cameras streaming {}",
        cti.display(),
        image.display()
    );
    let session = vimba.start(Some(&cti)).map_err(e)?;
    for info in session.cameras().map_err(e)? {
        println!(
            "\n{}: {}, serial {}, {:?}, through {}",
            info.id, info.model, info.serial, info.name, info.transport
        );
        let camera = session.open(Some(&info.id)).map_err(e)?;
        for name in ["WidthMax", "HeightMax", "Width", "Height", "TestPattern"] {
            println!(
                "- `{name}` reads {}",
                camera.get(name).unwrap_or_else(|e| e.to_string())
            );
        }
        report_image(options, &camera, &ours)?;
    }
    Ok(())
}

/// pylon's emulator: the frames it fails when asked (`ForceFailedBuffer`), and its camera's
/// going (`FirePnPCallback`), against what the grab and the removal callback say.
fn pylon_faults(options: &Options) -> Result<(), String> {
    let e = |e: genicam_probe::SdkError| e.to_string();
    let pylon = Pylon::load().map_err(e)?;
    pylon.emulator().map_err(e)?;
    let camera = open_pylon(&pylon, options.camera.as_deref())?;
    camera.watch_removal().map_err(e)?;
    for name in [
        "ForceFailedBuffer",
        "ForceFailedBufferCount",
        "FirePnPCallback",
        "FirePnPCallbackValue",
    ] {
        let feature = camera.feature(name).map_err(e)?;
        println!(
            "- `{name}`: {}",
            feature.map_or("absent".into(), |f| format!(
                "{:?}, reads {:?}",
                f.kind, f.value
            ))
        );
    }
    let counts = Arc::new(std::sync::Mutex::new((0u64, 0u64)));
    let deliver = {
        let counts = Arc::clone(&counts);
        move |frame: genicam_probe::Grabbed<'_>| {
            let mut counts = counts.lock().unwrap_or_else(|e| e.into_inner());
            match frame.complete {
                true => counts.0 += 1,
                false => counts.1 += 1,
            }
        }
    };
    let now = || *counts.lock().unwrap_or_else(|e| e.into_inner());
    let wait = |done: &dyn Fn((u64, u64)) -> bool| {
        let start = std::time::Instant::now();
        while !done(now()) && start.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        now()
    };
    let grabbing = camera.grab(8, Box::new(deliver)).map_err(e)?;
    let before = wait(&|(whole, _)| whole >= 5);
    let asked = camera
        .set("ForceFailedBufferCount", "3")
        .and_then(|()| camera.execute("ForceFailedBuffer"));
    let after = wait(&|(_, failed)| failed >= before.1 + 3);
    println!(
        "- **Failed on purpose** ({}): {} whole and {} failed before; {} whole and {} failed after",
        asked.map_or_else(
            |error| format!("refused: {error}"),
            |()| "3 asked for".into()
        ),
        before.0,
        before.1,
        after.0,
        after.1
    );
    let removals = PylonCamera::removals();
    let fired = camera.execute("FirePnPCallback");
    let start = std::time::Instant::now();
    while PylonCamera::removals() == removals && start.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let said = PylonCamera::removals() - removals;
    let frames = now();
    std::thread::sleep(Duration::from_secs(1));
    let later = now();
    println!(
        "- **Unplugged** (`FirePnPCallback`: {}): the removal callback ran {said} times within {:.2} s; \
         {} frames came in the second after; `Width` then reads {:?}",
        fired.map_or_else(|error| format!("refused: {error}"), |()| "ran".into()),
        start.elapsed().as_secs_f64(),
        later.0 + later.1 - frames.0 - frames.1,
        camera.get("Width")
    );
    let stopped = grabbing.stop();
    println!("- **Stopping** the grab after: {stopped:?}");
    Ok(())
}

/// Opens the camera and grabs a frame, saying how it went.
fn try_open(sdk: &Sdk, id: Option<&str>) -> Result<String, String> {
    let camera = open(sdk, id)?;
    let (summary, _) = probe::grab_for(camera.as_ref(), Duration::from_secs(1), 4, 0)
        .map_err(|e| e.to_string())?;
    Ok(format!(
        "opened, and grabbed {} frames in a second",
        summary.frames
    ))
}

/// Opens the camera, grabbing, says so, and holds it until its input closes.
fn hold(options: &Options) -> Result<(), String> {
    let sdk = load(options)?;
    let camera = open(&sdk, options.camera.as_deref())?;
    let grabbing = camera
        .grab(4, Box::new(|_| {}))
        .map_err(|e| e.to_string())?;
    println!("holding");
    std::io::stdout().flush().map_err(|e| e.to_string())?;
    let mut line = String::new();
    let _ = std::io::stdin().read_line(&mut line);
    grabbing.stop().map_err(|e| e.to_string())
}

/// This program again, with `command`, for the same SDK and camera.
fn child(options: &Options, command: &str, id: &str) -> Command {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("genicam-probe"));
    let mut child = Command::new(exe);
    child.arg(&options.sdk).args(["--camera", id]);
    if let Some(tl) = &options.transport {
        child.arg("--tl").arg(tl);
    }
    child.arg(command);
    child
}

fn child_says(options: &Options, id: &str) -> Result<String, String> {
    let out = child(options, "try-open", id)
        .output()
        .map_err(|e| e.to_string())?;
    let says = String::from_utf8_lossy(&out.stdout);
    Ok(says.lines().last().unwrap_or("nothing").to_owned())
}

/// Starts a holder of the camera, and waits for it to say it holds it.
fn holder(options: &Options, id: &str) -> Result<std::process::Child, String> {
    let mut holder = child(options, "hold", id)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let stdout = holder.stdout.take().ok_or("no output")?;
    let mut first = String::new();
    BufReader::new(stdout)
        .read_line(&mut first)
        .map_err(|e| e.to_string())?;
    match first.trim() == "holding" {
        true => Ok(holder),
        false => Err(format!("the holder said {first:?}")),
    }
}

fn share(options: &Options) -> Result<(), String> {
    let sdk = load(options)?;
    let first = open(&sdk, options.camera.as_deref())?;
    let id = first.info().id.clone();
    println!("- **Camera {id}, opened here and grabbing.**");
    let count = Arc::new(AtomicU64::new(0));
    let counter = Arc::clone(&count);
    let deliver = move |_: genicam_probe::Grabbed<'_>| {
        counter.fetch_add(1, Ordering::SeqCst);
    };
    let grabbing = first
        .grab(4, Box::new(deliver))
        .map_err(|e| e.to_string())?;
    // Whether the grab here still delivers: a frame within 2 s.
    let first_grab = || {
        let before = count.load(Ordering::SeqCst);
        let start = std::time::Instant::now();
        while count.load(Ordering::SeqCst) == before && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(10));
        }
        match count.load(Ordering::SeqCst) > before {
            true => "still delivers",
            false => "delivers nothing in 2 s",
        }
    };
    let again = open(&sdk, Some(&id)).map(drop);
    println!(
        "  - opened again in this process: {}; once that one is closed, the first's grab {}",
        again.map_or_else(|e| format!("refused: {e}"), |()| "opened".into()),
        first_grab()
    );
    println!(
        "  - opened in another process: {}; after it, the first's grab {}",
        child_says(options, &id)?,
        first_grab()
    );
    if let Err(error) = grabbing.stop() {
        println!("  - stopping the first's grab: {error}");
    }
    drop(first);
    println!(
        "  - once closed here, in another process: {}",
        child_says(options, &id)?
    );
    let mut held = holder(options, &id)?;
    println!("- **Held by another process.**");
    let here = open(&sdk, Some(&id)).map(|_| "opened".to_owned());
    println!(
        "  - opened here: {}",
        here.unwrap_or_else(|e| format!("refused: {e}"))
    );
    held.kill().map_err(|e| e.to_string())?;
    let _ = held.wait();
    println!("- **The holder killed.**");
    let here = open(&sdk, Some(&id)).map(|_| "opened".to_owned());
    println!(
        "  - opened here: {}",
        here.unwrap_or_else(|e| format!("refused: {e}"))
    );
    println!(
        "  - opened in another process: {}",
        child_says(options, &id)?
    );
    let others = match &sdk {
        Sdk::Pylon(pylon) => pylon.cameras().map_err(|e| e.to_string())?,
        Sdk::Vimba(session) => session.cameras().map_err(|e| e.to_string())?,
    };
    let other = others
        .iter()
        .find(|c| c.id != id && c.transport == first_transport(&others, &id));
    if let Some(other) = other {
        let a = open(&sdk, Some(&id))?;
        let b = open(&sdk, Some(&other.id)).map(|_| "opened".to_owned());
        println!(
            "- **Two cameras here at once,** {id} and {}: {}",
            other.id,
            b.unwrap_or_else(|e| format!("refused: {e}"))
        );
        drop(a);
    }
    Ok(())
}

fn first_transport(cameras: &[genicam_probe::CameraInfo], id: &str) -> String {
    let found = cameras.iter().find(|c| c.id == id);
    found.map(|c| c.transport.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn the_command_line_takes_an_sdk_a_command_and_options() {
        let options = parse(&args(
            "vimba --camera DEV_1 grab --seconds 5 --format Mono8 --format RGB8",
        ))
        .expect("parsed");
        assert_eq!(
            (options.sdk.as_str(), options.command.as_str()),
            ("vimba", "grab")
        );
        assert_eq!(options.camera.as_deref(), Some("DEV_1"));
        assert_eq!((options.seconds, options.formats.len()), (5, 2));
        assert!(parse(&args("pylon")).is_err());
        assert!(
            parse(&args("pylon grab --seconds"))
                .expect_err("no value")
                .contains("--seconds needs a value")
        );
        assert!(parse(&args("pylon grab extra")).is_err());
    }
}
