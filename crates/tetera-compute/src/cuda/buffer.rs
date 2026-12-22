//! Elements on a device: a [`CudaBuffer`], which is `tetera-node-api`'s device buffer.

use cudarc::driver::CudaSlice;
use std::fmt;
use std::sync::Arc;
use tetera_core::{Error, Result};
use tetera_node_api::{DeviceBuffer, DeviceValue, Raster, Sample};

/// Elements of `T` on a CUDA device. As a raster's samples it is `tetera-node-api`'s
/// [`DeviceBuffer`]: [`CudaBuffer::into_value`] makes one a value on a port, and
/// [`CudaBuffer::of`] finds it in one again.
pub struct CudaBuffer<T> {
    slice: CudaSlice<T>,
    device: String,
}

impl<T> CudaBuffer<T> {
    /// `slice`, on the device named `device`.
    pub(crate) fn new(slice: CudaSlice<T>, device: &str) -> Self {
        Self {
            slice,
            device: device.to_owned(),
        }
    }

    /// How many elements it holds.
    pub fn len(&self) -> usize {
        self.slice.len()
    }

    /// Whether it holds none.
    pub fn is_empty(&self) -> bool {
        self.slice.is_empty()
    }

    /// The `cudarc` slice, for a kernel to read.
    pub fn slice(&self) -> &CudaSlice<T> {
        &self.slice
    }

    /// The `cudarc` slice, for a kernel to write.
    pub fn slice_mut(&mut self) -> &mut CudaSlice<T> {
        &mut self.slice
    }
}

impl<T: Sample> CudaBuffer<T> {
    /// It, as the samples of `raster`, its rows `pitch` bytes apart: a value on the GPU,
    /// checked to be of the raster's sample type and to hold every row.
    pub fn into_value(self, raster: Raster, pitch: usize) -> Result<DeviceValue> {
        if raster.sample() != T::TYPE {
            return Err(Error::invalid_argument(format!(
                "a buffer of {} can't hold a raster of {}",
                T::TYPE,
                raster.sample()
            )));
        }
        DeviceValue::new(raster, pitch, Arc::new(self))
    }

    /// The buffer of `value`, if it is `T`s on a CUDA device.
    pub fn of(value: &DeviceValue) -> Result<&CudaBuffer<T>> {
        value.buffer_as::<CudaBuffer<T>>().ok_or_else(|| {
            Error::invalid_argument(format!(
                "a value on {} isn't {} on a CUDA device",
                value.buffer().device(),
                T::TYPE
            ))
        })
    }
}

impl<T: Send + Sync + 'static> DeviceBuffer for CudaBuffer<T> {
    fn device(&self) -> &str {
        &self.device
    }

    fn bytes(&self) -> usize {
        self.slice.num_bytes()
    }
}

impl<T> fmt::Debug for CudaBuffer<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CudaBuffer")
            .field("device", &self.device)
            .field("type", &std::any::type_name::<T>())
            .field("len", &self.slice.len())
            .finish()
    }
}

impl<T> Drop for CudaBuffer<T> {
    /// `cudarc` frees device memory on whichever thread drops it, without making its context
    /// current there, and keeps the error to fail the context's next call: and a buffer may
    /// be let go on any thread, a request's or a pool's. So the context is made current
    /// first, before the slice inside frees itself; a failure is the context's to report, as
    /// `cudarc`'s own are.
    fn drop(&mut self) {
        let ctx = self.slice.stream().context();
        ctx.record_err(ctx.bind_to_thread());
    }
}
