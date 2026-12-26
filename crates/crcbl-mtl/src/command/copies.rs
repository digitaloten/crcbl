//! Blit copies and the buffer clear.

use super::*;

impl MetalCommandEncoder {
    /// The blit encoder, opening one if the command buffer has none.
    ///
    /// `None` means the caller has already been told why — either recording had
    /// failed, or a pass is open and the seam forbids a copy there.
    pub(super) fn blit(&mut self) -> Option<Retained<ProtocolObject<dyn MTLBlitCommandEncoder>>> {
        if !self.ok() {
            return None;
        }
        if self.in_render_pass || self.in_compute_pass {
            self.fail(HalError::InvalidDescriptor(
                "a copy inside a pass: the seam places copies between passes, and opening a blit \
                 encoder here would end the pass's own encoder — taking its pipeline state and \
                 argument tables with it"
                    .to_string(),
            ));
            return None;
        }
        if let Open::Blit(encoder) = &self.open {
            return Some(encoder.clone());
        }
        self.close_open();
        let raw = self.raw.as_ref()?;
        let Some(encoder) = raw.blitCommandEncoder() else {
            self.fail(HalError::DeviceLost(
                "MTLCommandBuffer::blitCommandEncoder returned nil".to_string(),
            ));
            return None;
        };
        encoder.setLabel(Some(&NSString::from_str(COPY_ENCODER)));
        self.epoch += 1;
        self.open = Open::Blit(encoder.clone());
        Some(encoder)
    }

    /// Resolves a buffer handle, recording the failure if it does not.
    pub(super) fn buffer(
        &mut self,
        handle: BufferHandle,
    ) -> Option<Retained<ProtocolObject<dyn MTLBuffer>>> {
        let resolved = self.device.buffer_raw(handle);
        match resolved {
            Ok(raw) => Some(raw),
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }

    /// Resolves an image handle to its texture, seam format and dimensionality.
    fn image(&mut self, handle: crcbl_hal::ImageHandle) -> Option<ResolvedImage> {
        match self.device.image_raw(handle) {
            Ok(resolved) => Some(resolved),
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }

    /// Checks a copy's subresource against the texture it names, and returns
    /// the slice range to loop over.
    ///
    /// Metal's buffer↔texture and texture↔texture copies each move **one
    /// slice**, where the seam's [`ImageSubresourceLayers`] may name several, so
    /// every such copy is a loop and this is what bounds it. Metal does not
    /// bounds-check the slice or level, so an out-of-range one raises; refusing
    /// here keeps it an error the caller can catch.
    fn slices(
        &mut self,
        texture: &ProtocolObject<dyn MTLTexture>,
        subresource: ImageSubresourceLayers,
        what: &str,
    ) -> Option<Range<NSUInteger>> {
        let levels = texture.mipmapLevelCount();
        let slices = texture.arrayLength();
        let base = to_ns(u64::from(subresource.base_layer));
        let count = to_ns(u64::from(subresource.layer_count));
        if to_ns(u64::from(subresource.mip)) >= levels {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} names mip {} of an image with {levels}",
                subresource.mip
            )));
            return None;
        }
        if count == 0 || base.checked_add(count).is_none_or(|end| end > slices) {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} names layers {base}..{} of an image with {slices}",
                base.saturating_add(count)
            )));
            return None;
        }
        Some(base..base + count)
    }

    /// Everything a buffer↔image copy needs, once every bound has been checked.
    fn plan_buffer_image_copy(&mut self, copy: &BufferImageCopy, what: &str) -> Option<CopyPlan> {
        let buffer = self.buffer(copy.buffer)?;
        let image = self.image(copy.image)?;
        let (texture, format, image_type) = (image.raw, image.format, image.image_type);
        let Some(footprint) = conv::copy_footprint(format, copy.image_subresource.aspect, copy)
        else {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} names aspect {:?} of a {format:?} image, which is not one plane",
                copy.image_subresource.aspect
            )));
            return None;
        };
        let Some(origin) = conv::origin(copy.image_offset) else {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} has a negative texel offset: {:?}",
                copy.image_offset
            )));
            return None;
        };
        let is_3d = matches!(image_type, ImageType::D3);
        let size = conv::copy_size(copy.image_extent, is_3d);
        let slices = self.slices(&texture, copy.image_subresource, what)?;
        if !self.region_fits(&texture, copy.image_subresource.mip, origin, size, what) {
            return None;
        }
        // Metal wants the *source*/*destination* image stride only where there
        // is more than one image to stride between — a 3D copy, or a slice loop
        // whose regions really are `bytes_per_image` apart. For a single 2D
        // slice the parameter is unused and Metal's own header asks for 0.
        let slice_stride = if is_3d || slices.len() > 1 {
            footprint.bytes_per_image
        } else {
            0
        };
        // How many 2D images the buffer side spans: one per array slice, or one
        // per depth step for a volume. The product is right for either, because
        // whichever is not in play is 1.
        let images = (slices.len() as u64) * (size.depth as u64);
        let span = footprint
            .bytes_per_image
            .checked_mul(images)
            .and_then(|span| copy.buffer_offset.checked_add(span));
        if span.is_none_or(|end| end > buffer.length() as u64) {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} reads or writes {images} images of {} bytes from offset {} of a {}-byte \
                 buffer",
                footprint.bytes_per_image,
                copy.buffer_offset,
                buffer.length()
            )));
            return None;
        }
        Some(CopyPlan {
            buffer,
            buffer_offset: copy.buffer_offset,
            texture,
            footprint,
            slice_stride,
            origin,
            size,
            slices,
        })
    }

    /// Whether a copy region lies inside a texture's extent at `mip`.
    ///
    /// Metal bounds-checks none of this and raises on an overrun, so it is
    /// checked against the object's own dimensions — halved per mip level the
    /// way the chain is defined, with a floor of one texel.
    fn region_fits(
        &mut self,
        texture: &ProtocolObject<dyn MTLTexture>,
        mip: u32,
        origin: MTLOrigin,
        size: objc2_metal::MTLSize,
        what: &str,
    ) -> bool {
        let shift = u32::min(mip, NSUInteger::BITS - 1);
        let level = |extent: NSUInteger| (extent >> shift).max(1);
        let (width, height, depth) = (
            level(texture.width()),
            level(texture.height()),
            level(texture.depth()),
        );
        let fits = origin.x.saturating_add(size.width) <= width
            && origin.y.saturating_add(size.height) <= height
            && origin.z.saturating_add(size.depth) <= depth;
        if !fits {
            self.fail(HalError::InvalidDescriptor(format!(
                "{what} region at {origin:?} of {size:?} does not fit mip {mip}, which is \
                 {width}x{height}x{depth}"
            )));
        }
        fits
    }
}

impl MetalCommandEncoder {
    // --- copies ---

    pub(super) fn copy_buffer_to_buffer_impl(&mut self, copy: &BufferCopy) {
        let (Some(src), Some(dst)) = (self.buffer(copy.src), self.buffer(copy.dst)) else {
            return;
        };
        if copy.size == 0 {
            return;
        }
        // Metal does not bounds-check either end, so an overrun raises instead
        // of returning an error. Both are checked against the allocation's own
        // length, read off the object.
        for (buffer, offset, what) in [
            (&src, copy.src_offset, "source"),
            (&dst, copy.dst_offset, "destination"),
        ] {
            let end = offset.checked_add(copy.size);
            if end.is_none_or(|end| end > buffer.length() as u64) {
                self.fail(HalError::InvalidDescriptor(format!(
                    "copy_buffer_to_buffer {what} range {offset}..{} exceeds the buffer's {} bytes",
                    offset.saturating_add(copy.size),
                    buffer.length()
                )));
                return;
            }
        }
        let Some(encoder) = self.blit() else {
            return;
        };
        // SAFETY: `objc2` marks this unsafe because Metal bounds-checks neither
        // offset nor size. Both ranges were just checked against the two
        // buffers' own `length()` immediately above, and both objects are kept
        // alive by the `Retained` held across the call.
        unsafe {
            encoder.copyFromBuffer_sourceOffset_toBuffer_destinationOffset_size(
                &src,
                to_ns(copy.src_offset),
                &dst,
                to_ns(copy.dst_offset),
                to_ns(copy.size),
            );
        }
    }

    pub(super) fn copy_buffer_to_image_impl(&mut self, copy: &BufferImageCopy) {
        let Some(plan) = self.plan_buffer_image_copy(copy, "copy_buffer_to_image") else {
            return;
        };
        let Some(encoder) = self.blit() else {
            return;
        };
        for (index, slice) in plan.slices.clone().enumerate() {
            let offset = plan.buffer_offset + index as u64 * plan.footprint.bytes_per_image;
            // SAFETY: `objc2` marks this unsafe because Metal bounds-checks
            // neither the buffer range nor the region. `plan_buffer_image_copy`
            // checked the region against the texture's own extent at this mip
            // level, the slice against its `arrayLength`, and the whole buffer
            // span against the allocation's `length()`; both objects are kept
            // alive by the `Retained`s held across the call.
            unsafe {
                encoder
                    .copyFromBuffer_sourceOffset_sourceBytesPerRow_sourceBytesPerImage_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                        &plan.buffer,
                        to_ns(offset),
                        to_ns(plan.footprint.bytes_per_row),
                        to_ns(plan.slice_stride),
                        plan.size,
                        &plan.texture,
                        slice,
                        to_ns(u64::from(copy.image_subresource.mip)),
                        plan.origin,
                    );
            }
        }
    }

    pub(super) fn copy_image_to_buffer_impl(&mut self, copy: &BufferImageCopy) {
        let Some(plan) = self.plan_buffer_image_copy(copy, "copy_image_to_buffer") else {
            return;
        };
        let Some(encoder) = self.blit() else {
            return;
        };
        for (index, slice) in plan.slices.clone().enumerate() {
            let offset = plan.buffer_offset + index as u64 * plan.footprint.bytes_per_image;
            // SAFETY: as `copy_buffer_to_image`, with the two ends swapped —
            // the same `plan_buffer_image_copy` checked the same region, slice
            // range and buffer span.
            unsafe {
                encoder
                    .copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
                        &plan.texture,
                        slice,
                        to_ns(u64::from(copy.image_subresource.mip)),
                        plan.origin,
                        plan.size,
                        &plan.buffer,
                        to_ns(offset),
                        to_ns(plan.footprint.bytes_per_row),
                        to_ns(plan.slice_stride),
                    );
            }
        }
    }

    pub(super) fn copy_image_to_image_impl(&mut self, copy: &ImageCopy) {
        let (Some(src), Some(dst)) = (self.image(copy.src), self.image(copy.dst)) else {
            return;
        };
        let (src, dst, src_type) = (src.raw, dst.raw, src.image_type);
        let (Some(src_origin), Some(dst_origin)) =
            (conv::origin(copy.src_offset), conv::origin(copy.dst_offset))
        else {
            self.fail(HalError::InvalidDescriptor(format!(
                "copy_image_to_image has a negative texel offset: {:?} → {:?}",
                copy.src_offset, copy.dst_offset
            )));
            return;
        };
        let size = conv::copy_size(copy.extent, matches!(src_type, ImageType::D3));
        let (Some(src_slices), Some(dst_slices)) = (
            self.slices(&src, copy.src_subresource, "copy_image_to_image source"),
            self.slices(
                &dst,
                copy.dst_subresource,
                "copy_image_to_image destination",
            ),
        ) else {
            return;
        };
        if src_slices.len() != dst_slices.len() {
            self.fail(HalError::InvalidDescriptor(format!(
                "copy_image_to_image moves {} source layers into {} destination layers",
                src_slices.len(),
                dst_slices.len()
            )));
            return;
        }
        if !self.region_fits(&src, copy.src_subresource.mip, src_origin, size, "source")
            || !self.region_fits(
                &dst,
                copy.dst_subresource.mip,
                dst_origin,
                size,
                "destination",
            )
        {
            return;
        }
        let Some(encoder) = self.blit() else {
            return;
        };
        for (src_slice, dst_slice) in src_slices.zip(dst_slices) {
            // SAFETY: `objc2` marks this unsafe because Metal bounds-checks
            // neither the region nor the slice. `region_fits` checked the region
            // against each texture's own extent at the named mip level and
            // `slices` checked both slice ranges against their `arrayLength`;
            // both textures are kept alive by the `Retained`s held here.
            unsafe {
                encoder
                    .copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                        &src,
                        src_slice,
                        to_ns(u64::from(copy.src_subresource.mip)),
                        src_origin,
                        size,
                        &dst,
                        dst_slice,
                        to_ns(u64::from(copy.dst_subresource.mip)),
                        dst_origin,
                    );
            }
        }
    }

    /// Zeroes a buffer range with `fillBuffer:range:value:`.
    ///
    /// **Metal's fill repeats a byte, not a word**, which is the reason the
    /// seam's verb has no `value` to refuse: a `u32` whose four bytes are not
    /// identical had no Metal encoding at all, so this backend used to reject
    /// most of them rather than fill with the low byte and leave a caller to
    /// find out from a corrupt indirect count. Zero is the same byte four times
    /// over, so the verb that is left encodes exactly on every device — which
    /// is why
    /// [`Capability::BufferFillZero`](crcbl_hal::Capability::BufferFillZero)
    /// is answered `Yes` here with nothing withheld.
    ///
    /// # The one refusal left
    ///
    /// A range running past the end of the buffer is the caller's arithmetic,
    /// so it is [`HalError::InvalidDescriptor`] naming the range: no fallback
    /// would help, and the same call with a smaller `size` works. An empty
    /// range is not an error — it encodes nothing and returns.
    pub(super) fn clear_buffer_impl(&mut self, buffer: BufferHandle, offset: u64, size: u64) {
        // **The refusal that used to open this function is gone with the
        // seam's `value`.** `fillBuffer:range:value:` repeats a single byte, so
        // this backend had to reject any `u32` whose four bytes differed —
        // which is why `Capability::BufferFillWord` existed at all. A clear
        // writes zero, and zero has the same encoding either way.
        let Some(raw) = self.buffer(buffer) else {
            return;
        };
        if size == 0 {
            return;
        }
        if offset
            .checked_add(size)
            .is_none_or(|end| end > raw.length() as u64)
        {
            self.fail(HalError::InvalidDescriptor(format!(
                "clear_buffer range {offset}..{} exceeds the buffer's {} bytes",
                offset.saturating_add(size),
                raw.length()
            )));
            return;
        }
        let Some(encoder) = self.blit() else {
            return;
        };
        encoder.fillBuffer_range_value(&raw, NSRange::new(to_ns(offset), to_ns(size)), 0);
    }
}

/// A buffer↔image copy with every bound already checked.
struct CopyPlan {
    buffer: Retained<ProtocolObject<dyn MTLBuffer>>,
    buffer_offset: u64,
    texture: Retained<ProtocolObject<dyn MTLTexture>>,
    footprint: conv::CopyFootprint,
    /// What Metal is told the image stride is; `0` for a single 2D slice, which
    /// is what its header asks for.
    slice_stride: u64,
    origin: MTLOrigin,
    size: objc2_metal::MTLSize,
    slices: Range<NSUInteger>,
}
