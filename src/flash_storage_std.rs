#![cfg(feature = "std")]
use super::{FlashStorage, LsaError};

#[allow(unused)]
pub const STD_PAGE_SIZE: usize = 256;
#[allow(unused)]
pub const STD_SECTOR_SIZE: usize = 4096;
#[allow(unused)]
pub const PHYSICAL_FLASH_SIZE: usize = 0x2000;

#[allow(unused)]
pub struct StdFlash<'a> {
    pub(crate) log: &'a mut [u8],
}

#[allow(unused)]
impl<'a> StdFlash<'a> {
    pub fn new(log: &'a mut [u8]) -> Self {
        Self { log }
    }
}

impl FlashStorage for StdFlash<'_> {
    type Error = LsaError;
    const PAGE_SIZE: usize = STD_PAGE_SIZE;
    const SECTOR_SIZE: usize = STD_SECTOR_SIZE;

    fn log(&self) -> &[u8] {
        self.log
    }

    fn capacity(&self) -> usize {
        PHYSICAL_FLASH_SIZE
    }

    /// # Errors
    /// Returns an error if the page is unaligned, incorrectly sized,
    /// out of bounds, or requires an invalid bit transition.
    fn write_page(&mut self, log_offset: usize, page_buffer: &[u8]) -> Result<(), LsaError> {
        if !log_offset.is_multiple_of(Self::PAGE_SIZE) || page_buffer.len() != Self::PAGE_SIZE {
            return Err(LsaError::FlashUnaligned);
        }
        let page_end = log_offset.checked_add(Self::PAGE_SIZE).ok_or(LsaError::OffsetOverflow)?;
        let flash_page = self.log.get_mut(log_offset..page_end).ok_or(LsaError::FlashOutOfBounds)?;
        // Check that all requested bit transitions are valid before writing.
        // Flash can only transition bits from 1 to 0.
        if flash_page.iter().zip(page_buffer).any(|(&existing, &new)| (existing & new) != new) {
            return Err(LsaError::FlashWriteError);
        }
        // Simulate NOR flash programming.
        for (existing, &new) in flash_page.iter_mut().zip(page_buffer) {
            *existing &= new;
        }
        Ok(())
    }

    /// Clears the live bit (bit 7) at `log_offset`.
    /// # Errors
    /// Returns an error if the offset is outside the flash region.
    fn clear_live_bit(&mut self, log_offset: usize) -> Result<(), LsaError> {
        const LIVE_BIT_MASK: u8 = 0x7F;
        if log_offset >= self.log.len() {
            return Err(LsaError::WritePastEndOfLog);
        }
        self.log[log_offset] &= LIVE_BIT_MASK;
        Ok(())
    }

    /// Erases the sector containing the specified offset.
    ///
    /// # Errors
    /// Returns an error if the sector is unaligned or outside the flash region.
    fn erase_sector(&mut self, log_offset: usize) -> Result<(), LsaError> {
        const BYTE_ERASED: u8 = 0xFF;
        if !log_offset.is_multiple_of(Self::SECTOR_SIZE) {
            return Err(LsaError::FlashUnaligned);
        }
        let sector_end = log_offset.checked_add(Self::SECTOR_SIZE).ok_or(LsaError::FlashOutOfBounds)?;
        let sector = self.log.get_mut(log_offset..sector_end).ok_or(LsaError::FlashOutOfBounds)?;
        // Don't erase an already-erased sector.
        if sector.iter().all(|&byte| byte == BYTE_ERASED) {
            return Ok(());
        }
        sector.fill(BYTE_ERASED);

        Ok(())
    }
}
