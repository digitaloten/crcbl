//! Writing a buffer from the host, and reading one back.

use crcbl_hal::{
    BackendKind,
    BufferHandle,
    HalError,
    MemoryLocation,
    ReadbackDesc,
    ReadbackHandle,
    ReadbackState,
};
use objc2_metal::{
    MTLBuffer,
    MTLCommandBuffer,
    MTLCommandBufferStatus,
};

use crate::handle::{
    lookup,
    lookup_mut,
    take_owned,
};

use super::{
    MetalDevice,
    ReadbackEntry,
    ReadbackWait,
};

impl MetalDevice {
    pub(super) fn write_buffer_impl(
        &self,
        buffer: BufferHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<(), HalError> {
        let state = self.state();
        let entry = lookup(&state.buffers, "buffer", buffer, &*self.inner)?;
        if entry.location != MemoryLocation::HostUpload {
            return Err(HalError::InvalidDescriptor(format!(
                "write_buffer needs HostUpload memory; this one is {:?}, which Metal reaches \
                 through a blit from a staging buffer — record a copy_buffer_to_buffer instead",
                entry.location
            )));
        }
        let end = offset.checked_add(data.len() as u64).ok_or_else(|| {
            HalError::InvalidDescriptor("write_buffer range overflows".to_string())
        })?;
        if end > entry.size {
            return Err(HalError::InvalidDescriptor(format!(
                "write_buffer range {offset}..{end} exceeds the buffer's {} bytes",
                entry.size
            )));
        }
        if data.is_empty() {
            return Ok(());
        }
        let contents = entry.raw.contents();
        // SAFETY: `contents` points at `entry.size` bytes of a `Shared`
        // allocation this device made, the range was bounds-checked against
        // that size immediately above, and the two regions cannot overlap
        // because `data` is a caller-owned slice and the destination is the
        // buffer's own storage. The pointer does not escape this block, and the
        // device lock is held for the whole copy.
        unsafe {
            core::ptr::copy_nonoverlapping(
                data.as_ptr(),
                contents.as_ptr().cast::<u8>().add(offset as usize),
                data.len(),
            );
        }
        Ok(())
    }

    pub(super) fn request_readback_impl(
        &self,
        desc: &ReadbackDesc<'_>,
    ) -> Result<ReadbackHandle, HalError> {
        let mut state = self.state();
        let entry = lookup(&state.buffers, "buffer", desc.buffer, &*self.inner)?;
        if entry.location != MemoryLocation::HostReadback {
            return Err(HalError::InvalidDescriptor(format!(
                "request_readback needs a HostReadback buffer; this one is {:?}",
                entry.location
            )));
        }
        let end = desc
            .offset
            .checked_add(desc.size)
            .ok_or_else(|| HalError::InvalidDescriptor("readback range overflows".to_string()))?;
        if end > entry.size {
            return Err(HalError::InvalidDescriptor(format!(
                "readback range {}..{end} exceeds the buffer's {} bytes",
                desc.offset, entry.size
            )));
        }

        let wait = match desc.after {
            Some(after) => {
                let semaphore = lookup(
                    &state.semaphores,
                    "semaphore",
                    after.semaphore,
                    &*self.inner,
                )?;
                if semaphore.shared.is_none() {
                    return Err(HalError::Unsupported {
                        backend: BackendKind::Metal,
                        what: "ReadbackDesc::after must name a timeline semaphore",
                    });
                }
                ReadbackWait::Timeline {
                    semaphore: after.semaphore,
                    value: after.value,
                }
            }
            None => ReadbackWait::Submission(state.last_submission.clone()),
        };
        let handle = state.readbacks.insert(ReadbackEntry {
            owner: self.inner.id,
            buffer: desc.buffer,
            offset: desc.offset,
            size: desc.size,
            wait,
        });
        Ok(self.stamp(handle))
    }

    pub(super) fn poll_readback_impl(
        &self,
        readback: ReadbackHandle,
        out: &mut [u8],
    ) -> Result<ReadbackState, HalError> {
        let mut state = self.state();
        let entry = lookup(&state.readbacks, "readback", readback, &*self.inner)?;
        if out.len() as u64 != entry.size {
            return Err(HalError::InvalidDescriptor(format!(
                "poll_readback needs exactly {} bytes, got {}",
                entry.size,
                out.len()
            )));
        }
        let timeline = match &entry.wait {
            ReadbackWait::Submission(None) => None,
            ReadbackWait::Submission(Some(command_buffer)) => match command_buffer.status() {
                MTLCommandBufferStatus::Completed => None,
                MTLCommandBufferStatus::Error => {
                    return Err(HalError::DeviceLost(format!(
                        "the submission a readback was waiting for failed: {}",
                        crate::fault::describe(command_buffer)
                    )));
                }
                _ => return Ok(ReadbackState::Pending),
            },
            &ReadbackWait::Timeline { semaphore, value } => Some((semaphore, value)),
        };
        if let Some((semaphore, value)) = timeline {
            // Resolved from the handle stored at request time, so a
            // semaphore destroyed in between fails lookup here rather than
            // being dereferenced after its last reference went.
            let entry = lookup_mut(&mut state.semaphores, "semaphore", semaphore, &*self.inner)?;
            let Some(shared) = entry.shared.clone() else {
                return Err(HalError::Unsupported {
                    backend: BackendKind::Metal,
                    what: "ReadbackDesc::after must name a timeline semaphore",
                });
            };
            if entry.reached(&shared) < value {
                return Ok(ReadbackState::Pending);
            }
        }
        let entry = lookup(&state.readbacks, "readback", readback, &*self.inner)?;
        if entry.size == 0 {
            return Ok(ReadbackState::Ready);
        }
        // Resolved from the handle stored at request time for the same reason:
        // a buffer destroyed between request and poll fails lookup rather than
        // having its freed `contents` read.
        let buffer = lookup(&state.buffers, "buffer", entry.buffer, &*self.inner)?;
        let contents = buffer.raw.contents();
        // SAFETY: `contents` covers the whole `Shared` allocation, the range was
        // bounds-checked against `entry.size` at request time and `out.len()`
        // was just checked to equal it, the completion point above has been
        // reached so the GPU's writes are visible, and the read happens under
        // the device lock with the pointer never escaping this block.
        unsafe {
            core::ptr::copy_nonoverlapping(
                contents.as_ptr().cast::<u8>().add(entry.offset as usize),
                out.as_mut_ptr(),
                out.len(),
            );
        }
        Ok(ReadbackState::Ready)
    }

    pub(super) fn destroy_readback_impl(&self, readback: ReadbackHandle) {
        // No driver object of its own: the mapping belongs to the buffer, which
        // the caller still owns, and the retained command buffer is released
        // with the entry. Dropping the tracking entry is the whole of it.
        let mut state = self.state();
        take_owned(&mut state.readbacks, readback, &*self.inner);
    }
}
