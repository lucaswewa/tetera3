//! The nodes' GPU (ADR-0017): a [`CudaBackend`] is `tetera-node-api`'s [`Gpu`], which copies
//! rasters to the device and back. A raster goes up in one copy, its rows as far apart as on
//! the host, so its pitch is the host's stride; and comes back as the raster it was, its
//! rows as far apart as on the device.

use super::{CudaBackend, CudaBuffer};
use cudarc::driver::DeviceRepr;
use tetera_core::{Error, Result};
use tetera_node_api::{
    AnyImage, DeviceValue, Gpu, Image, Mask, Mosaic, Raster, RasterKind, Sample, SampleType, Sites,
    Value,
};

impl Gpu for CudaBackend {
    fn name(&self) -> &str {
        CudaBackend::name(self)
    }

    fn upload(&self, value: &Value) -> Result<DeviceValue> {
        match value {
            Value::Raw(mosaic) => match mosaic.sites() {
                Sites::U8(sites) => self.upload_image(mosaic.raster(), sites),
                Sites::U16(sites) => self.upload_image(mosaic.raster(), sites),
            },
            Value::Image(AnyImage::U8(image)) => self.upload_image(image.raster(), image),
            Value::Image(AnyImage::U16(image)) => self.upload_image(image.raster(), image),
            Value::Image(AnyImage::F32(image)) => self.upload_image(image.raster(), image),
            Value::Mask(mask) => self.upload_image(mask.raster(), mask.image()),
            other => Err(Error::invalid_argument(format!(
                "only a raster on the host goes to {}, not {}",
                CudaBackend::name(self),
                other.port_type()
            ))),
        }
    }

    fn download(&self, value: &DeviceValue) -> Result<Value> {
        let raster = value.raster();
        let device = value.buffer().device();
        if device != CudaBackend::name(self) {
            return Err(Error::invalid_argument(format!(
                "a value on {device} can't be copied from {}",
                CudaBackend::name(self)
            )));
        }
        match (raster.kind, raster.sample()) {
            (
                RasterKind::Raw {
                    pattern,
                    significant_bits,
                    ..
                },
                SampleType::U8,
            ) => Mosaic::new(pattern, significant_bits, self.download_image::<u8>(value)?)
                .map(Value::Raw),
            (
                RasterKind::Raw {
                    pattern,
                    significant_bits,
                    ..
                },
                _,
            ) => Mosaic::new(
                pattern,
                significant_bits,
                self.download_image::<u16>(value)?,
            )
            .map(Value::Raw),
            (RasterKind::Mask, _) => Mask::new(self.download_image::<u8>(value)?).map(Value::Mask),
            (RasterKind::Image { .. }, SampleType::U8) => {
                Ok(Value::Image(AnyImage::U8(self.download_image(value)?)))
            }
            (RasterKind::Image { .. }, SampleType::U16) => {
                Ok(Value::Image(AnyImage::U16(self.download_image(value)?)))
            }
            (RasterKind::Image { .. }, SampleType::F32) => {
                Ok(Value::Image(AnyImage::F32(self.download_image(value)?)))
            }
        }
    }
}

impl CudaBackend {
    /// `image`'s samples, padding and all, copied up in one, as `raster`.
    fn upload_image<T: Sample + DeviceRepr>(
        &self,
        raster: Raster,
        image: &Image<T>,
    ) -> Result<DeviceValue> {
        let buffer = CudaBackend::upload(self, image.samples())?;
        buffer.into_value(raster, image.stride() * size_of::<T>())
    }

    /// `value`'s samples copied down in one, from its first row's start to its last row's
    /// end, as an image of its size, its rows as far apart as on the device.
    fn download_image<T: Sample + DeviceRepr>(&self, value: &DeviceValue) -> Result<Image<T>> {
        let raster = value.raster();
        let buffer = CudaBuffer::<T>::of(value)?;
        // `DeviceValue::new` checked that the pitch is whole samples, at least a row, and
        // that the buffer holds every row.
        let stride = value.pitch() / size_of::<T>();
        let row = raster.row_bytes() / size_of::<T>();
        let len = stride * (raster.height as usize - 1) + row;
        let mut samples = vec![T::default(); len];
        self.download_prefix(buffer, &mut samples)?;
        Image::with_stride(
            raster.width,
            raster.height,
            raster.channels(),
            stride,
            samples,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cuda_or_skip;
    use std::sync::Arc;
    use tetera_core::ErrorKind;
    use tetera_core::frame::BayerPattern;
    use tetera_node_api::{Channels, Context, DeviceBuffer};

    /// A buffer on a device that isn't CUDA's.
    #[derive(Debug)]
    struct Elsewhere(usize);

    impl DeviceBuffer for Elsewhere {
        fn device(&self) -> &str {
            "fake:0"
        }

        fn bytes(&self) -> usize {
            self.0
        }
    }

    /// A GPU that isn't CUDA's.
    #[derive(Debug)]
    struct FakeGpu;

    impl Gpu for FakeGpu {
        fn name(&self) -> &str {
            "fake:0"
        }

        fn upload(&self, _: &Value) -> Result<DeviceValue> {
            Err(Error::internal("fake"))
        }

        fn download(&self, _: &DeviceValue) -> Result<Value> {
            Err(Error::internal("fake"))
        }
    }

    fn grey<T: Sample>(width: u32, height: u32, stride: usize, f: impl Fn(usize) -> T) -> Image<T> {
        let samples = (0..stride * height as usize).map(f).collect();
        Image::with_stride(width, height, Channels::One, stride, samples).unwrap()
    }

    fn round_trip(gpu: &CudaBackend, value: Value) {
        let on_gpu = Gpu::upload(gpu, &value).unwrap();
        assert_eq!(on_gpu.raster(), value.raster().unwrap());
        assert_eq!(on_gpu.buffer().device(), "cuda:0");
        let back = Gpu::download(gpu, &on_gpu).unwrap();
        assert_eq!(back, value, "{:?}", value.port_type());
    }

    #[test]
    fn every_raster_goes_to_the_device_and_back_as_it_was() {
        let gpu = cuda_or_skip!();
        let words = grey(5, 3, 8, |i| (i * 977 % 4_096) as u16);
        round_trip(
            &gpu,
            Value::Raw(Mosaic::new(BayerPattern::Rggb, 12, words).unwrap()),
        );
        let bytes = grey(7, 2, 7, |i| i as u8);
        round_trip(
            &gpu,
            Value::Raw(Mosaic::new(BayerPattern::Bggr, 8, bytes).unwrap()),
        );
        let rgb: Vec<u8> = (0..4 * 3 * 3).map(|i| (i * 7) as u8).collect();
        let rgb = Image::new(4, 3, Channels::Three, rgb).unwrap();
        round_trip(&gpu, Value::Image(AnyImage::U8(rgb)));
        let rgba: Vec<u8> = (0..2 * 2 * 4).map(|i| i as u8).collect();
        let rgba = Image::new(2, 2, Channels::Four, rgba).unwrap();
        round_trip(&gpu, Value::Image(AnyImage::U8(rgba)));
        round_trip(
            &gpu,
            Value::Image(AnyImage::U16(grey(3, 4, 3, |i| i as u16 * 1_000))),
        );
        let floats = grey(3, 3, 5, |i| i as f32 * 0.25 - 1.0);
        round_trip(&gpu, Value::Image(AnyImage::F32(floats)));
        let mask = Mask::from_fn(6, 5, |x, y| (x + y) % 3 == 0).unwrap();
        round_trip(&gpu, Value::Mask(mask));
    }

    #[test]
    fn the_last_rows_padding_is_optional_and_the_pitch_is_the_hosts_stride() {
        let gpu = cuda_or_skip!();
        // Two rows of 3, 4 apart, the last without its padding: 7 samples.
        let image =
            Image::with_stride(3, 2, Channels::One, 4, vec![1u16, 2, 3, 0, 4, 5, 6]).unwrap();
        let on_gpu = Gpu::upload(&gpu, &Value::Image(AnyImage::U16(image.clone()))).unwrap();
        assert_eq!(on_gpu.pitch(), 8, "4 samples of 2 bytes");
        assert_eq!(on_gpu.buffer().bytes(), 14);
        let Value::Image(AnyImage::U16(back)) = Gpu::download(&gpu, &on_gpu).unwrap() else {
            panic!("an image of words");
        };
        assert_eq!(
            back.rows().collect::<Vec<_>>(),
            image.rows().collect::<Vec<_>>()
        );
        assert_eq!(back.stride(), 4);
    }

    #[test]
    fn only_rasters_on_the_host_go_up_and_only_cudas_come_down() {
        let gpu = cuda_or_skip!();
        let err = Gpu::upload(&gpu, &Value::Scalar(1.0)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidArgument, "{err}");
        let image = Value::Image(AnyImage::U8(grey(2, 2, 2, |i| i as u8)));
        let on_gpu = Gpu::upload(&gpu, &image).unwrap();
        let err = Gpu::upload(&gpu, &Value::Device(on_gpu.clone())).unwrap_err();
        assert!(
            err.to_string().contains("only a raster on the host"),
            "{err}"
        );
        let raster = image.raster().unwrap();
        let elsewhere = DeviceValue::new(raster, 2, Arc::new(Elsewhere(4))).unwrap();
        let err = Gpu::download(&gpu, &elsewhere).unwrap_err();
        assert!(err.to_string().contains("a value on fake:0"), "{err}");
        // A CUDA buffer of another device: its type is right, and its device's name refuses it.
        let slice = gpu.stream().alloc_zeros::<u8>(4).unwrap();
        let other = CudaBuffer::new(slice, "cuda:1")
            .into_value(raster, 2)
            .unwrap();
        let err = Gpu::download(&gpu, &other).unwrap_err();
        assert!(
            err.to_string()
                .contains("a value on cuda:1 can't be copied from cuda:0"),
            "{err}"
        );
        assert_eq!(Gpu::name(&gpu), "cuda:0");
    }

    #[test]
    fn a_buffer_is_a_value_of_its_own_sample_type_only() {
        let gpu = cuda_or_skip!();
        let raster = Value::Image(AnyImage::F32(grey(2, 2, 2, |_| 0.0f32)))
            .raster()
            .unwrap();
        let floats = gpu.zeros::<f32>(4).unwrap();
        let value = floats.into_value(raster, 8).unwrap();
        assert_eq!(CudaBuffer::<f32>::of(&value).unwrap().len(), 4);
        let err = CudaBuffer::<u16>::of(&value).unwrap_err();
        assert!(
            err.to_string().contains("isn't u16 on a CUDA device"),
            "{err}"
        );
        let words = gpu.zeros::<u16>(4).unwrap();
        let err = words.into_value(raster, 8).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a buffer of u16 can't hold a raster of f32"
        );
        let short = gpu.zeros::<f32>(3).unwrap();
        assert!(
            short.into_value(raster, 8).is_err(),
            "too short for two rows"
        );
    }

    #[test]
    fn a_step_finds_the_backend_behind_its_gpu() {
        let gpu = cuda_or_skip!();
        let context = Context::on_gpu(&gpu);
        let found = CudaBackend::from_gpu(context.gpu().unwrap()).unwrap();
        assert_eq!(found.name(), "cuda:0");
        assert!(CudaBackend::from_gpu(&FakeGpu).is_none());
    }

    #[test]
    fn another_devices_buffer_is_no_cuda_buffer() {
        let raster = Value::Mask(Mask::from_fn(2, 2, |_, _| true).unwrap())
            .raster()
            .unwrap();
        let value = DeviceValue::new(raster, 2, Arc::new(Elsewhere(4))).unwrap();
        let err = CudaBuffer::<u8>::of(&value).unwrap_err();
        assert_eq!(
            err.to_string(),
            "a value on fake:0 isn't u8 on a CUDA device"
        );
        assert!(CudaBackend::from_gpu(&FakeGpu).is_none());
        assert_eq!(FakeGpu.name(), "fake:0");
        assert!(FakeGpu.upload(&Value::Scalar(0.0)).is_err());
        assert!(FakeGpu.download(&value).is_err());
    }
}
