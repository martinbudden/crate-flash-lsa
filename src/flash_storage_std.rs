#![cfg(feature = "std")]
use super::{FlashStorage, LsaError, LsaWriter};

pub const STD_PAGE_SIZE: usize = 256;
pub const STD_SECTOR_SIZE: usize = 4096;

impl FlashStorage for LsaWriter<'_> {
    type Error = LsaError;
    const PAGE_SIZE: usize = STD_PAGE_SIZE;
    const SECTOR_SIZE: usize = STD_SECTOR_SIZE;

    /// # Errors
    fn write_page(&mut self, log_offset: usize, page_buffer: &[u8]) -> Result<(), LsaError> {
        if !log_offset.is_multiple_of(Self::PAGE_SIZE) {
            return Err(LsaError::FlashUnaligned);
        }

        let page_range = log_offset..log_offset + page_buffer.len();
        let flash_page = self.log.get_mut(page_range).ok_or(LsaError::FlashOutOfBounds)?;
        // Check that all requested bit transitions are valid before writing.
        // Flash can only transition bits from 1 to 0.
        if flash_page.iter().zip(page_buffer).any(|(&existing, &byte)| (existing & byte) != byte) {
            return Err(LsaError::FlashWriteError);
        }
        for (existing, &byte) in flash_page.iter_mut().zip(page_buffer) {
            *existing &= byte;
        }
        Ok(())
    }

    /// Clears the live bit (bit-7) at `log_offset`.
    /// # Errors
    #[inline]
    fn clear_live_bit(&mut self, log_offset: usize) -> Result<(), LsaError> {
        const LIVE_BIT_MASK: u8 = 0x7F;

        if log_offset >= self.log.len() {
            return Err(LsaError::WritePastEndOfLog);
        }
        // Find the start of the page that contains log_offset.
        let page_start = (log_offset / Self::PAGE_SIZE) * Self::PAGE_SIZE;
        let byte_offset = log_offset - page_start;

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

        Ok(())
    }

    /// # Errors
    fn erase_sector(&mut self, log_offset: usize) -> Result<(), LsaError> {
        const BYTE_ERASED: u8 = 0xFF;
        let sector_start = (log_offset / Self::SECTOR_SIZE) * Self::SECTOR_SIZE;

        let mut sector_buffer = [BYTE_ERASED; Self::SECTOR_SIZE];

        let sector_end = sector_start.checked_add(Self::SECTOR_SIZE).ok_or(LsaError::FlashOutOfBounds)?;
        let sector = self.log.get(sector_start..sector_end).ok_or(LsaError::FlashOutOfBounds)?;
        sector_buffer.copy_from_slice(sector);
        // Don't erase an already-erased sector.
        if sector_buffer.iter().all(|&byte| byte == BYTE_ERASED) {
            return Ok(());
        }
        let sector = self.log.get_mut(sector_start..sector_end).ok_or(LsaError::FlashOutOfBounds)?;
        sector.fill(BYTE_ERASED);

        Ok(())
    }
}
