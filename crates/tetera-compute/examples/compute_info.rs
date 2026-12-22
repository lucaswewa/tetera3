//! What computes here: the backend chosen and why, the CPU's workers, and the GPU: its
//! memory, its driver, NVRTC, what kernels compile to, and the kernel cache, with the sample
//! kernel loaded from it.
//!
//! `cargo run -p tetera-compute --example compute_info`, its kernels cached in the temporary
//! folder's `tetera-compute-example\kernels`, or in the folder given after `--`. Set
//! `TETERA_FORCE_CPU=1` to see the CPU chosen instead.

use std::path::PathBuf;
use tetera_compute::Compute;
use tetera_compute::ops::SCALE;
use tetera_compute::select::version;
use tetera_core::{Clock, SystemClock};

fn main() -> tetera_core::Result<()> {
    let cache = (std::env::args_os().nth(1).map(PathBuf::from)).unwrap_or_else(|| {
        std::env::temp_dir()
            .join("tetera-compute-example")
            .join("kernels")
    });
    let clock = SystemClock::new();
    let start = clock.now();
    let compute = Compute::detect(&cache)?;
    let ms = clock.now().saturating_since(start).as_secs_f64() * 1e3;
    println!("Backend: {}: {}", compute.kind(), compute.why());
    println!("         chosen in {ms:.0} ms");
    println!("CPU:     {} worker threads", compute.cpu().threads());
    let Some(gpu) = compute.cuda() else {
        return Ok(());
    };
    let info = gpu.info();
    let gib = |bytes: u64| bytes as f64 / f64::from(1u32 << 30);
    let (free, total) = gpu.memory()?;
    println!(
        "GPU:     {}, {}, compute capability {}",
        gpu.name(),
        info.name,
        version(info.compute_capability)
    );
    println!(
        "         {:.1} GiB, {:.1} GiB free; the budgets share {:.1} GiB",
        gib(total),
        gib(free),
        gib(gpu.budgets().capacity())
    );
    let driver = gpu.driver();
    println!(
        "Driver:  {}, running CUDA up to {}",
        driver.library,
        version(driver.cuda)
    );
    match gpu.nvrtc() {
        Ok(nvrtc) => {
            let archs: Vec<String> = nvrtc
                .architectures
                .iter()
                .map(|a| format!("sm_{a}"))
                .collect();
            println!(
                "NVRTC:   {}, version {}",
                nvrtc.library,
                version(nvrtc.version)
            );
            println!("         for {}", archs.join(", "));
        }
        Err(why) => println!("NVRTC:   none: {why}"),
    }
    match gpu.target() {
        Ok(target) => println!("Target:  {target}"),
        Err(why) => println!("Target:  none: {why}"),
    }
    println!("Cache:   {}", gpu.cache().display());
    let start = clock.now();
    let module = gpu.module(&SCALE)?;
    let ms = clock.now().saturating_since(start).as_secs_f64() * 1e3;
    println!(
        "Kernel:  {}, {} for {}, in {ms:.1} ms",
        module.name(),
        module.origin(),
        module.target()
    );
    Ok(())
}
