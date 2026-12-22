//! A full frame through scale and offset on both backends, timed, and the two results
//! compared bit for bit (ADR-0017): the path every later kernel takes.
//!
//! `cargo run --release -p tetera-compute --example twin_scale` for the GPU and its twin, or
//! with `TETERA_FORCE_CPU=1` for the CPU alone. `-- --smoke` does one pass instead of the best
//! of ten, and says so. The CPU is timed by the system's monotonic clock, the GPU by events
//! on its stream.

use tetera_compute::ops::{SCALE, scale_offset_cpu};
use tetera_compute::{Compute, Tolerance, compare};
use tetera_core::{Clock, SystemClock};

/// The MIChrome 20's full frame.
const WIDTH: usize = 5_472;
const HEIGHT: usize = 3_648;

fn main() -> tetera_core::Result<()> {
    let smoke = std::env::args().any(|arg| arg == "--smoke");
    let passes = if smoke { 1 } else { 10 };
    let n = WIDTH * HEIGHT;
    // 12-bit samples spread over the whole range, normalised to 0..1 less a black level.
    let input: Vec<u16> = (0..n)
        .map(|i| ((i * 2_654_435_761) % 4_096) as u16)
        .collect();
    let (scale, offset) = (1.0 / 4_095.0f32, -64.0 / 4_095.0f32);

    let cache = std::env::temp_dir()
        .join("tetera-compute-example")
        .join("kernels");
    let compute = Compute::detect(&cache)?;
    println!("Backend: {}: {}", compute.kind(), compute.why());
    println!("Frame:   {WIDTH} × {HEIGHT}, {n} samples, best of {passes}");

    let clock = SystemClock::new();
    let mut on_cpu = vec![0.0f32; n];
    let mut best = f64::INFINITY;
    for _ in 0..passes {
        let start = clock.now();
        scale_offset_cpu(compute.cpu(), &input, scale, offset, &mut on_cpu)?;
        best = best.min(clock.now().saturating_since(start).as_secs_f64() * 1e3);
    }
    println!(
        "CPU:     {best:7.2} ms on {} threads",
        compute.cpu().threads()
    );

    if let Some(gpu) = compute.cuda() {
        let budget = gpu.budgets().reserve("twin_scale", (n * (2 + 4)) as u64)?;
        let _input_grant = budget.allocate((n * 2) as u64)?;
        let _output_grant = budget.allocate((n * 4) as u64)?;
        let mib = |bytes: u64| bytes as f64 / 1_048_576.0;
        println!(
            "VRAM:    {:.0} MiB of a {:.0} MiB budget, of {:.0} MiB the budgets share",
            mib(budget.used()),
            mib(budget.limit()),
            mib(gpu.budgets().capacity())
        );

        let mut on_device = None;
        let up = gpu.time_ms(|| {
            on_device = Some(gpu.upload(&input)?);
            Ok(())
        })?;
        let on_device = on_device.expect("the upload ran");
        let mut out = gpu.zeros::<f32>(n)?;
        // The first launch loads the module: compiled, or read from the cache.
        gpu.scale_offset(&on_device, scale, offset, &mut out)?;
        let mut kernel = f32::INFINITY;
        for _ in 0..passes {
            let ms = gpu.time_ms(|| gpu.scale_offset(&on_device, scale, offset, &mut out))?;
            kernel = kernel.min(ms);
        }
        let mut on_gpu = Vec::new();
        let down = gpu.time_ms(|| {
            on_gpu = gpu.download(&out)?;
            Ok(())
        })?;
        let module = gpu.module(&SCALE)?;
        println!(
            "CUDA:    {kernel:7.2} ms in the kernel, {} for {}",
            module.origin(),
            module.target()
        );
        println!("         {up:7.2} ms up, {down:7.2} ms down, from pageable memory");

        let comparison = compare(&on_cpu, &on_gpu, Tolerance::EXACT)?;
        println!("Twins:   {comparison}");
        comparison.check()?;
    }

    let checksum: f64 = on_cpu.iter().map(|&v| f64::from(v)).sum();
    println!("Mean:    {:.6}", checksum / n as f64);
    if smoke {
        println!("\nsmoke: ok");
    }
    Ok(())
}
