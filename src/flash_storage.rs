use crate::LsaError;
use embedded_storage::nor_flash::{MultiwriteNorFlash, NorFlash, ReadNorFlash};

#[cfg(feature = "rp")]
const PAGE_SIZE: usize = 256;
#[cfg(feature = "rp")]
const SECTOR_SIZE: usize = 4096;
#[cfg(feature = "std")]
const PAGE_SIZE: usize = 256;
#[cfg(feature = "std")]
const SECTOR_SIZE: usize = 4096;

/// Flash storage abstraction.
pub trait FlashStorage: ReadNorFlash + NorFlash + MultiwriteNorFlash {
    /// Memory mapped log of the underlying flash.
    fn log(&self) -> &[u8];

    /// Offset of log from start of flash.
    fn log_offset(&self) -> usize;

    /// Write page to flash.
    /// # Errors
    fn write_page(&mut self, log_offset: usize, page_buffer: &[u8]) -> Result<(), LsaError> {
        if !log_offset.is_multiple_of(PAGE_SIZE) || page_buffer.len() != PAGE_SIZE {
            return Err(LsaError::FlashUnaligned);
        }

        let page_range = log_offset..log_offset + page_buffer.len();

        let flash_page = self.log().get(page_range).ok_or(LsaError::FlashReadError)?;

        // Check that all requested bit transitions are valid before writing.
        // Flash can only transition bits from 1 to 0.
        if flash_page.iter().zip(page_buffer).any(|(&existing, &new)| (existing & new) != new) {
            return Err(LsaError::FlashWriteError);
        }
        let physical_offset = self.log_offset().checked_add(log_offset).ok_or(LsaError::OffsetOverflow)?;
        let physical_offset = u32::try_from(physical_offset).map_err(|_| LsaError::FlashOutOfBounds)?;
        self.write(physical_offset, page_buffer).map_err(|_| LsaError::FlashWriteError)?;

        Ok(())
    }

    /// Clears the live bit (bit-7) at `log_offset`.
    /// # Errors
    /// Returns an error if the offset is outside the flash region.
    fn clear_live_bit(&mut self, log_offset: usize) -> Result<(), LsaError> {
        const LIVE_BIT_MASK: u8 = 0x7F;

        if log_offset >= self.capacity() {
            return Err(LsaError::WritePastEndOfLog);
        }
        // Find the start of the page that contains log_offset.
        let page_start = (log_offset / PAGE_SIZE) * PAGE_SIZE;
        let byte_offset = log_offset - page_start;

        let mut page_buffer = [0u8; PAGE_SIZE];
        let physical_page_start = self.log_offset().checked_add(page_start).ok_or(LsaError::FlashOutOfBounds)?;
        let physical_page_start = u32::try_from(physical_page_start).map_err(|_| LsaError::FlashOutOfBounds)?;
        self.read(physical_page_start, &mut page_buffer).map_err(|_| LsaError::FlashReadError)?;
        let byte = page_buffer[byte_offset];
        let byte_cleared = byte & LIVE_BIT_MASK;
        // Only write the page if the live bit was changed.
        if byte != byte_cleared {
            page_buffer[byte_offset] = byte_cleared;
            self.write(physical_page_start, &page_buffer).map_err(|_| LsaError::FlashWriteError)?;
        }

        Ok(())
    }

    /// Erases a sector by setting all bytes to `0xFF`.
    /// Does not erase the sector if it is already erased.
    /// # Errors
    /// Returns an error if the sector is unaligned or outside the flash region.
    fn erase_sector(&mut self, log_offset: usize) -> Result<(), LsaError> {
        const BYTE_ERASED: u8 = 0xFF;
        let sector_start = (log_offset / SECTOR_SIZE) * SECTOR_SIZE;

        let mut sector_buffer = [BYTE_ERASED; SECTOR_SIZE];

        let physical_sector_start = sector_start.checked_add(self.log_offset()).ok_or(LsaError::FlashOutOfBounds)?;
        let sector_start = u32::try_from(physical_sector_start).map_err(|_| LsaError::FlashOutOfBounds)?;
        self.read(sector_start, &mut sector_buffer).map_err(|_| LsaError::FlashReadError)?;
        // Don't erase an already-erased sector.
        if sector_buffer.iter().all(|&byte| byte == BYTE_ERASED) {
            return Ok(());
        }
        #[allow(clippy::cast_possible_truncation)]
        let sector_end = sector_start.checked_add(SECTOR_SIZE as u32).ok_or(LsaError::FlashOutOfBounds)?;
        self.erase(sector_start, sector_end).map_err(|_| LsaError::FlashEraseError)?;

        Ok(())
    }
}
