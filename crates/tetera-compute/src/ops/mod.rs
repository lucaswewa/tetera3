//! Operations with a twin on each backend (ADR-0017). The first, scale and offset, 16-bit
//! samples to floats, is the sample kernel, which proves the path every later one takes:
//! [`SCALE`]'s CUDA kernel fuses the multiply and the add, and so does its CPU twin,
//! [`scale_offset_cpu`], so the two agree bit for bit.

use crate::kernels::KernelSource;
use crate::{Compute, CpuBackend, CudaBackend, CudaBuffer};
use cudarc::driver::{LaunchConfig, PushKernelArg};
use rayon::prelude::*;
use tetera_core::{Error, Result};

/// `scale.cu`: scale and offset 16-bit samples to floats, fused.
pub const SCALE: KernelSource = KernelSource::new("scale", include_str!("scale.cu"));

/// Threads in a block, for one-dimensional kernels.
pub const BLOCK: u32 = 256;

/// Samples a CPU worker takes at a time.
const CHUNK: usize = 65_536;

fn same_length(input: usize, output: usize) -> Result<()> {
    if input == output {
        Ok(())
    } else {
        Err(Error::invalid_argument(format!(
            "{input} samples can't fill {output} outputs"
        )))
    }
}

/// A launch of a thread for each of `n` elements, in blocks of [`BLOCK`].
pub fn linear(n: u32) -> LaunchConfig {
    LaunchConfig {
        grid_dim: (n.div_ceil(BLOCK), 1, 1),
        block_dim: (BLOCK, 1, 1),
        shared_mem_bytes: 0,
    }
}

/// The CPU twin: `out[i] = input[i] × scale + offset`, fused.
pub fn scale_offset_cpu(
    cpu: &CpuBackend,
    input: &[u16],
    scale: f32,
    offset: f32,
    out: &mut [f32],
) -> Result<()> {
    same_length(input.len(), out.len())?;
    cpu.install(|| {
        (out.par_chunks_mut(CHUNK).zip(input.par_chunks(CHUNK))).for_each(|(out, input)| {
            for (o, &i) in out.iter_mut().zip(input) {
                *o = f32::from(i).mul_add(scale, offset);
            }
        });
    });
    Ok(())
}

/// Scale and offset on whichever backend `compute` chose, from and to host memory.
pub fn scale_offset(compute: &Compute, input: &[u16], scale: f32, offset: f32) -> Result<Vec<f32>> {
    if let Some(gpu) = compute.cuda() {
        let on_device = gpu.upload(input)?;
        let mut out = gpu.zeros::<f32>(input.len())?;
        gpu.scale_offset(&on_device, scale, offset, &mut out)?;
        return gpu.download(&out);
    }
    let mut out = vec![0.0; input.len()];
    scale_offset_cpu(compute.cpu(), input, scale, offset, &mut out)?;
    Ok(out)
}

impl CudaBackend {
    /// The CUDA kernel: `out[i] = input[i] × scale + offset`, fused, queued on the default
    /// stream. It returns without waiting; a download, or
    /// [`synchronize`](CudaBackend::synchronize), waits.
    pub fn scale_offset(
        &self,
        input: &CudaBuffer<u16>,
        scale: f32,
        offset: f32,
        out: &mut CudaBuffer<f32>,
    ) -> Result<()> {
        self.scale_offset_with(&SCALE, input, scale, offset, out)
    }

    /// `kernel`'s `scale_offset_u16_f32` run as [`scale_offset`](CudaBackend::scale_offset)
    /// runs [`SCALE`]'s: for the kernels broken on purpose, to see the twin harness catch
    /// them.
    #[allow(unsafe_code)]
    fn scale_offset_with(
        &self,
        kernel: &KernelSource,
        input: &CudaBuffer<u16>,
        scale: f32,
        offset: f32,
        out: &mut CudaBuffer<f32>,
    ) -> Result<()> {
        same_length(input.len(), out.len())?;
        if input.is_empty() {
            return Ok(());
        }
        let n = u32::try_from(input.len()).map_err(|_| {
            Error::invalid_argument(format!(
                "{} samples are more than one launch takes",
                input.len()
            ))
        })?;
        let function = self.function(kernel, "scale_offset_u16_f32")?;
        let mut launch = self.stream().launch_builder(&function);
        (launch.arg(out.slice_mut()).arg(input.slice()))
            .arg(&scale)
            .arg(&offset)
            .arg(&n);
        // SAFETY: the kernel's parameters are (float*, const unsigned short*, float, float,
        // unsigned int), and the arguments match them in order and type. It writes out[i] and
        // reads in[i] only for i < n, and both buffers hold n elements, as checked above.
        unsafe { launch.launch(linear(n)) }.map_err(|e| {
            crate::cuda::hardware(&format!("the {} kernel's launch", kernel.name), e)
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cuda_or_skip;
    use crate::twin::{Tolerance, compare};

    fn samples(n: usize) -> Vec<u16> {
        (0..n)
            .map(|i| ((i * 2_654_435_761) % 65_536) as u16)
            .collect()
    }

    /// The scale and offset of a 12-bit camera's samples to 0 to 1, less a black level.
    const SCALE_12_BIT: f32 = 1.0 / 4_095.0;
    const BLACK: f32 = -0.031_25;

    #[test]
    fn the_cpu_scales_and_offsets_every_sample() {
        let cpu = CpuBackend::new(4).unwrap();
        let input = [0u16, 1, 4_095, 65_535];
        let mut out = [f32::NAN; 4];
        scale_offset_cpu(&cpu, &input, 0.5, -2.0, &mut out).unwrap();
        assert_eq!(out, [-2.0, -1.5, 2_045.5, 32_765.5]);
        let mut short = [0.0f32; 3];
        let err = scale_offset_cpu(&cpu, &input, 1.0, 0.0, &mut short).unwrap_err();
        assert_eq!(err.to_string(), "4 samples can't fill 3 outputs");
    }

    #[test]
    fn the_cpu_fuses_the_multiply_and_the_add() {
        let cpu = CpuBackend::new(1).unwrap();
        // 3 × the float nearest 1/3 is just above 1: fused, that excess survives the −1;
        // unfused, the product rounds to 1 first and the excess is lost.
        let (scale, offset) = (1.0 / 3.0f32, -1.0f32);
        let mut out = [0.0f32];
        scale_offset_cpu(&cpu, &[3], scale, offset, &mut out).unwrap();
        assert_eq!(out[0].to_bits(), 3.0f32.mul_add(scale, offset).to_bits());
        assert!(out[0] > 0.0 && out[0] < 1e-7, "{}", out[0]);
        assert_eq!(3.0f32 * scale + offset, 0.0, "unfused rounds twice");
    }

    #[test]
    fn work_larger_than_a_chunk_is_shared_out_whole() {
        let cpu = CpuBackend::new(3).unwrap();
        let input = samples(3 * CHUNK + 17);
        let mut out = vec![0.0f32; input.len()];
        scale_offset_cpu(&cpu, &input, 2.0, 1.0, &mut out).unwrap();
        assert!((out.iter().zip(&input)).all(|(&o, &i)| o == f32::from(i) * 2.0 + 1.0));
    }

    #[test]
    fn the_chosen_backend_does_the_work() {
        let compute = Compute::cpu_only().unwrap();
        assert_eq!(
            scale_offset(&compute, &[10, 20], 0.25, 1.0).unwrap(),
            [3.5, 6.0]
        );
        assert_eq!(linear(257).grid_dim, (2, 1, 1));
        assert_eq!(linear(256).grid_dim, (1, 1, 1));
    }

    /// The kernel on the GPU, and its twin on the CPU, on the same input.
    fn twins(
        gpu: &CudaBackend,
        kernel: &KernelSource,
        input: &[u16],
        scale: f32,
        offset: f32,
    ) -> (Vec<f32>, Vec<f32>) {
        let cpu = CpuBackend::new(0).unwrap();
        let mut on_cpu = vec![0.0f32; input.len()];
        scale_offset_cpu(&cpu, input, scale, offset, &mut on_cpu).unwrap();
        let mut out = gpu.zeros::<f32>(input.len()).unwrap();
        let on_device = gpu.upload(input).unwrap();
        gpu.scale_offset_with(kernel, &on_device, scale, offset, &mut out)
            .unwrap();
        (on_cpu, gpu.download(&out).unwrap())
    }

    #[test]
    fn the_sample_kernel_and_its_twin_agree_bit_for_bit() {
        let gpu = cuda_or_skip!();
        for n in [1, 255, 256, 257, 1_000_003, 5_472 * 3_648] {
            let (on_cpu, on_gpu) = twins(&gpu, &SCALE, &samples(n), SCALE_12_BIT, BLACK);
            let comparison = compare(&on_cpu, &on_gpu, Tolerance::EXACT).unwrap();
            assert!(comparison.passes(), "{n} samples: {comparison}");
            assert!(comparison.check().is_ok());
        }
        let (on_cpu, on_gpu) = twins(&gpu, &SCALE, &[3], 1.0 / 3.0, -1.0);
        assert_eq!(
            on_gpu[0].to_bits(),
            on_cpu[0].to_bits(),
            "fused on the GPU too"
        );
        assert!(on_gpu[0] > 0.0);
        let compute = Compute::from_probe(&crate::SystemProbe::new(), gpu.cache()).unwrap();
        assert_eq!(scale_offset(&compute, &[8], 0.5, 0.0).unwrap(), [4.0]);
    }

    /// [`SCALE`] with its bound off by one: the last sample is never written.
    const SHORT: KernelSource = KernelSource::new(
        "broken_bound",
        "extern \"C\" __global__ void scale_offset_u16_f32(float* out, \
         const unsigned short* in, float scale, float offset, unsigned int n) {\n\
             unsigned int i = blockIdx.x * blockDim.x + threadIdx.x;\n\
             if (i + 1 < n) out[i] = fmaf((float)in[i], scale, offset);\n\
         }\n",
    );

    /// [`SCALE`] reading the sample before its own: each value off by one place.
    const SHIFTED: KernelSource = KernelSource::new(
        "broken_index",
        "extern \"C\" __global__ void scale_offset_u16_f32(float* out, \
         const unsigned short* in, float scale, float offset, unsigned int n) {\n\
             unsigned int i = blockIdx.x * blockDim.x + threadIdx.x;\n\
             if (i < n) out[i] = fmaf((float)in[i > 0 ? i - 1 : 0], scale, offset);\n\
         }\n",
    );

    /// [`SCALE`] with its multiply and add written apart: rounded each, as the source says.
    const UNFUSED: KernelSource = KernelSource::new(
        "unfused",
        "extern \"C\" __global__ void scale_offset_u16_f32(float* out, \
         const unsigned short* in, float scale, float offset, unsigned int n) {\n\
             unsigned int i = blockIdx.x * blockDim.x + threadIdx.x;\n\
             if (i < n) out[i] = (float)in[i] * scale + offset;\n\
         }\n",
    );

    #[test]
    fn a_kernel_off_by_one_is_caught_by_the_harness() {
        let gpu = cuda_or_skip!();
        let n = 1_000_003;
        let (on_cpu, on_gpu) = twins(&gpu, &SHORT, &samples(n), SCALE_12_BIT, BLACK);
        let comparison = compare(&on_cpu, &on_gpu, Tolerance::EXACT).unwrap();
        assert_eq!(comparison.beyond, 1, "{comparison}");
        assert_eq!(
            comparison.first.unwrap().index,
            n - 1,
            "the last sample, never written"
        );
        assert_eq!(
            comparison.worst.unwrap().actual,
            0.0,
            "left as it was zeroed"
        );
        let err = comparison.check().unwrap_err();
        assert!(
            err.to_string()
                .starts_with("a kernel and its twin disagree"),
            "{err}"
        );

        let (on_cpu, on_gpu) = twins(&gpu, &SHIFTED, &samples(n), SCALE_12_BIT, BLACK);
        let comparison = compare(&on_cpu, &on_gpu, Tolerance::relative(1e-3)).unwrap();
        assert!(comparison.beyond > n / 2, "{comparison}");
        assert_eq!(comparison.first.unwrap().index, 1, "{comparison}");
        assert!(comparison.check().is_err());
    }

    #[test]
    fn a_multiply_and_an_add_are_rounded_each_as_the_source_writes_them() {
        let gpu = cuda_or_skip!();
        // The unfused kernel against an unfused twin: bit for bit, as NVRTC is told
        // `--fmad=false`, and so doesn't fuse them itself.
        let input = samples(1_000_003);
        let mut unfused = gpu.zeros::<f32>(input.len()).unwrap();
        let on_device = gpu.upload(&input).unwrap();
        gpu.scale_offset_with(&UNFUSED, &on_device, SCALE_12_BIT, BLACK, &mut unfused)
            .unwrap();
        let on_gpu = gpu.download(&unfused).unwrap();
        let twin: Vec<f32> = input
            .iter()
            .map(|&i| f32::from(i) * SCALE_12_BIT + BLACK)
            .collect();
        let comparison = compare(&twin, &on_gpu, Tolerance::EXACT).unwrap();
        assert!(comparison.passes(), "{comparison}");

        // Against the fused twin it differs where the rounding does, within a stated bound.
        let (fused, unfused) = twins(&gpu, &UNFUSED, &[3, 4_095, 12_345], 1.0 / 3.0, -1.0);
        let exact = compare(&fused, &unfused, Tolerance::EXACT).unwrap();
        assert!(!exact.passes(), "{exact}");
        assert_eq!(exact.first.unwrap().index, 0, "{exact}");
        let bound = Tolerance {
            absolute: 1e-6,
            relative: 1e-6,
        };
        assert!(compare(&fused, &unfused, bound).unwrap().passes());
    }

    #[test]
    fn the_kernel_refuses_mismatched_buffers_and_skips_empty_ones() {
        let gpu = cuda_or_skip!();
        let input = gpu.upload(&[1u16, 2, 3]).unwrap();
        let mut short = gpu.zeros::<f32>(2).unwrap();
        assert!(gpu.scale_offset(&input, 1.0, 0.0, &mut short).is_err());
        let empty = gpu.upload::<u16>(&[]).unwrap();
        let mut none = gpu.upload::<f32>(&[]).unwrap();
        gpu.scale_offset(&empty, 1.0, 0.0, &mut none).unwrap();
    }

    #[test]
    fn synchronize_waits_for_every_queued_kernel() {
        use cudarc::driver::sys::CUevent_flags::CU_EVENT_DEFAULT;
        let gpu = cuda_or_skip!();
        let n = 5_472 * 3_648;
        let input = gpu.upload(&samples(n)).unwrap();
        let mut out = gpu.zeros::<f32>(n).unwrap();
        gpu.synchronize().unwrap();
        let start = gpu.stream().record_event(Some(CU_EVENT_DEFAULT)).unwrap();
        // Some milliseconds of work, queued in microseconds: launches don't wait.
        for _ in 0..50 {
            gpu.scale_offset(&input, 1.0, 0.0, &mut out).unwrap();
        }
        let end = gpu.stream().record_event(Some(CU_EVENT_DEFAULT)).unwrap();
        gpu.synchronize().unwrap();
        assert!(
            end.is_complete(),
            "synchronize returned before the queued kernels were done"
        );
        assert!(start.elapsed_ms(&end).unwrap() > 0.0);
    }
}
