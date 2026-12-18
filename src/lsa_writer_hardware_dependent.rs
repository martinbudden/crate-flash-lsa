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
        bank_offset: usize,
        page_buffer: &[u8; LsaWriter::PAGE_SIZE],
    ) -> Result<(), LsaError> {
        if !bank_offset.is_multiple_of(Self::PAGE_SIZE) {
            return Err(LsaError::FlashUnaligned);
        }

        let page_range = bank_offset..bank_offset + page_buffer.len();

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

        #[cfg(feature = "rp")]
        {
            let physical_offset = self.bank_offset.checked_add(bank_offset).ok_or(LsaError::FlashOutOfBounds)?;
            let physical_offset = u32::try_from(physical_offset).map_err(|_| LsaError::FlashOutOfBounds)?;
            self.flash.blocking_write(physical_offset, page_buffer)?;
        }

        Ok(())
    }

    /// Clears the live bit (bit-7) at `log_offset`.
    /// # Errors
    #[inline]
    pub fn clear_live_bit(&mut self, log_offset: usize) -> Result<(), LsaError> {
        const LIVE_BIT_MASK: u8 = 0x7F;

        if log_offset >= self.log.len() {
            return Err(LsaError::WritePastEndOfLog);
        }
        // Find the start of the page that contains log_offset.
        let page_start = (log_offset / Self::PAGE_SIZE) * Self::PAGE_SIZE;
        let byte_offset = log_offset - page_start;

        #[cfg(feature = "std")]
        {
            let mut page_buffer = [0u8; Self::PAGE_SIZE];
            let page_end = page_start.checked_add(Self::PAGE_SIZE).ok_or(LsaError::FlashOutOfBounds)?;
            let page = self.log.get(page_start..page_end).ok_or(LsaError::FlashOutOfBounds)?;
            page_buffer.copy_from_slice(page);
            let byte = page_buffer[byte_offset];
            let byte_cleared = byte & LIVE_BIT_MASK;
            // Only write the page if the live bit was changed.
            if byte != byte_cleared {
                page_buffer[byte_offset] = byte_cleared;
                let destination = self.log.get_mut(page_start..page_end).ok_or(LsaError::FlashOutOfBounds)?;
                destination.copy_from_slice(&page_buffer);
            }
        }

        #[cfg(feature = "rp")]
        {
            let mut page_buffer = [0u8; Self::PAGE_SIZE];
            let physical_page_start = self.bank_offset.checked_add(page_start).ok_or(LsaError::FlashOutOfBounds)?;
            let physical_page_start = u32::try_from(physical_page_start).map_err(|_| LsaError::FlashOutOfBounds)?;
            self.flash.blocking_read(physical_page_start, &mut page_buffer).map_err(|_| LsaError::FlashReadError)?;
            let byte = page_buffer[byte_offset];
            let byte_cleared = byte & LIVE_BIT_MASK;
            // Only write the page if the live bit was changed.
            if byte != byte_cleared {
                page_buffer[byte_offset] = byte_cleared;
                self.flash.blocking_write(physical_page_start, &page_buffer).map_err(|_| LsaError::FlashWriteError)?;
            }
        }

        Ok(())
    }
    #[allow(unused)]
    /// # Errors
    pub fn erase_flash_sector(&mut self, log_offset: usize) -> Result<(), LsaError> {
        const BYTE_ERASED: u8 = 0xFF;
        let sector_start = (log_offset / Self::SECTOR_SIZE) * Self::SECTOR_SIZE;

        let mut sector_buffer = [BYTE_ERASED; Self::SECTOR_SIZE];

        #[cfg(feature = "std")]
        {
            let sector_end = sector_start.checked_add(Self::SECTOR_SIZE).ok_or(LsaError::FlashOutOfBounds)?;
            let sector = self.log.get(sector_start..sector_end).ok_or(LsaError::FlashOutOfBounds)?;
            sector_buffer.copy_from_slice(sector);
            // Don't erase an already-erased sector.
            if sector_buffer.iter().all(|&byte| byte == BYTE_ERASED) {
                return Ok(());
            }
            let sector = self.log.get_mut(sector_start..sector_end).ok_or(LsaError::FlashOutOfBounds)?;
            sector.fill(BYTE_ERASED);
        }

        #[cfg(feature = "rp")]
        {
            let physical_sector_start = sector_start.checked_add(self.bank_offset).ok_or(LsaError::FlashOutOfBounds)?;
            let sector_start = u32::try_from(physical_sector_start).map_err(|_| LsaError::FlashOutOfBounds)?;
            self.flash.blocking_read(sector_start, &mut sector_buffer).map_err(|_| LsaError::FlashReadError)?;
            // Don't erase an already-erased sector.
            if sector_buffer.iter().all(|&byte| byte == BYTE_ERASED) {
                return Ok(());
            }
            let sector_end = sector_start.checked_add(Self::SECTOR_SIZE_U32).ok_or(LsaError::FlashOutOfBounds)?;
            self.flash.blocking_erase(sector_start, sector_end).map_err(|_| LsaError::FlashEraseError)?;
        }

        Ok(())
    }
}
