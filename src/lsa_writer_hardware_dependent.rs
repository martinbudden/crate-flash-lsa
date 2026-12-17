use super::{LsaError, LsaWriter};

unsafe extern "C" {
    static __lsa_log_start: u8;
    static __lsa_log_end: u8;
}

#[cfg(feature = "rp")]
impl From<embassy_rp::flash::Error> for LsaError {
    fn from(err: embassy_rp::flash::Error) -> Self {
        match err {
            embassy_rp::flash::Error::OutOfBounds => Self::FlashOutOfBounds,
            embassy_rp::flash::Error::Unaligned => Self::FlashUnaligned,
            embassy_rp::flash::Error::InvalidCore => Self::FlashInvalidCore,
            embassy_rp::flash::Error::Other => Self::FlashError,
        }
    }
}

impl LsaWriter<'_> {
    /// # Errors
    pub fn write_page_to_flash(
        &mut self,
        flash_offset: usize,
        page_buffer: &[u8; LsaWriter::PAGE_SIZE],
    ) -> Result<(), LsaError> {
        if !flash_offset.is_multiple_of(Self::PAGE_SIZE) {
            return Err(LsaError::FlashUnaligned);
        }
        let page_start = flash_offset;
        let page_range = page_start..page_start + page_buffer.len();

        let flash_page = self.log.get_mut(page_range).ok_or(LsaError::FlashReadError)?;

        // Check that all requested bit transitions are valid before writing.
        // Flash can only transition bits from 1 to 0.
        if flash_page.iter().zip(page_buffer).any(|(&existing, &byte)| (existing & byte) != byte) {
            return Err(LsaError::FlashWriteError);
        }
        #[cfg(feature = "std")]
        for (existing, &byte) in flash_page.iter_mut().zip(page_buffer) {
            *existing &= byte;
        }

        #[allow(clippy::cast_possible_truncation)]
        #[cfg(feature = "rp")]
        self.flash.blocking_write(flash_offset as u32, page_buffer)?;
        Ok(())
    }

    /// Clears the live bit (bit-7) at `flash_offset`.
    /// # Errors
    #[inline]
    pub fn clear_live_bit(&mut self, flash_offset: usize) -> Result<(), LsaError> {
        const LIVE_BIT_MASK: u8 = 0x7F;
        let mut page_buffer = [0u8; Self::PAGE_SIZE];

        // Find the start of the page that contains flash_offset.
        let page_start = flash_offset / Self::PAGE_SIZE * Self::PAGE_SIZE;

        #[cfg(feature = "std")]
        {
            let page = self.log.get(page_start..(page_start + Self::PAGE_SIZE)).ok_or(LsaError::FlashReadError)?;
            page_buffer.copy_from_slice(page);
        }
        #[allow(clippy::cast_possible_truncation)]
        #[cfg(feature = "rp")]
        self.flash.blocking_read(page_start as u32, &mut page_buffer).map_err(|_| LsaError::FlashReadError)?;

        // Position within the page
        let byte_offset = flash_offset - page_start;
        let byte = page_buffer[byte_offset];
        let byte_cleared = byte & LIVE_BIT_MASK;
        // Only write the byte if it has changed.
        if byte != byte_cleared {
            page_buffer[byte_offset] = byte_cleared;
            _ = page_buffer;
            #[cfg(feature = "std")]
            self.log[page_start..(page_start + Self::PAGE_SIZE)].copy_from_slice(&page_buffer);

            #[cfg(feature = "rp")]
            #[allow(clippy::cast_possible_truncation)]
            self.flash.blocking_write(page_start as u32, &page_buffer).map_err(|_| LsaError::FlashEraseError)?;
        }
        Ok(())
    }

    #[allow(unused)]
    /// # Errors
    pub fn erase_flash_sector(&mut self, flash_offset: usize) -> Result<(), LsaError> {
        const BYTE_ERASED: u8 = 0xFF;

        let sector_start = (flash_offset / Self::SECTOR_SIZE) * Self::SECTOR_SIZE;
        let sector_end = sector_start + Self::SECTOR_SIZE;

        #[cfg(feature = "std")]
        {
            let sector_range = sector_start..sector_end;
            let sector = self.log.get_mut(sector_range).ok_or(LsaError::FlashReadError)?;
            // Don't erase an already-erased sector.
            if sector.iter().all(|&b| b == BYTE_ERASED) {
                return Ok(());
            }
            sector.fill(BYTE_ERASED);
        }

        #[allow(clippy::cast_possible_truncation)]
        #[cfg(feature = "rp")]
        {
            let sector_start = sector_start as u32;
            let sector_end = sector_end as u32;
            let mut sector_buffer = [BYTE_ERASED; Self::SECTOR_SIZE];
            self.flash.blocking_read(sector_start, &mut sector_buffer).map_err(|_| LsaError::FlashReadError)?;
            // Don't erase an already-erased sector.
            if sector_buffer.iter().all(|&b| b == BYTE_ERASED) {
                return Ok(());
            }
            self.flash.blocking_erase(sector_start, sector_end).map_err(|_| LsaError::FlashEraseError)?;
        }

        Ok(())
    }
}
