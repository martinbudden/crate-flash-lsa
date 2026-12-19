#![cfg(feature = "rp")]
use super::{FlashStorage, LsaError};

use embassy_rp::{
    flash::{Blocking, Flash},
    peripherals::FLASH,
};

#[allow(unused)]
pub const RP_PAGE_SIZE: usize = 256;
#[allow(unused)]
pub const RP_SECTOR_SIZE: usize = 4096;
#[allow(unused)]
pub const RP_SECTOR_SIZE_U32: u32 = 4096;
#[cfg(feature = "rp")]
const PHYSICAL_FLASH_SIZE: usize = 0x20_0000;

#[allow(unused)]
pub struct RpFlash<'a> {
    pub(crate) log: &'a mut [u8],
    /// The offset of the flash bank from the start of the flash memory.
    flash: Flash<'a, FLASH, Blocking, PHYSICAL_FLASH_SIZE>,
    /// The offset of the flash bank from the start of the flash memory.
    pub(crate) bank_start: usize,
}

#[allow(unused)]
impl<'a> RpFlash<'a> {
    pub fn new(log: &'a mut [u8]) -> Self {
        // Take ownership of the hardware peripherals block
        #[allow(clippy::default_trait_access)]
        let peripherals = embassy_rp::init(Default::default());
        let flash = Flash::<_, Blocking, PHYSICAL_FLASH_SIZE>::new_blocking(peripherals.FLASH);
        Self { log, flash, bank_start: 0 }
    }

    /// Set the `bank_start` of a newly constructed `RpFlash`.
    #[must_use]
    pub fn with_bank(mut self, bank_start: usize) -> Self {
        self.bank_start = bank_start;
        self
    }
}

impl FlashStorage for RpFlash<'_> {
    type Error = LsaError;
    const PAGE_SIZE: usize = RP_PAGE_SIZE;
    const SECTOR_SIZE: usize = RP_SECTOR_SIZE;

    fn log(&self) -> &[u8] {
        self.log
    }

    fn capacity(&self) -> usize {
        PHYSICAL_FLASH_SIZE
    }

    /// # Errors
    fn write_page(&mut self, log_offset: usize, page_buffer: &[u8]) -> Result<(), LsaError> {
        if !log_offset.is_multiple_of(Self::PAGE_SIZE) {
            return Err(LsaError::FlashUnaligned);
        }

        let page_range = log_offset..log_offset + page_buffer.len();

        let flash_page = self.log.get_mut(page_range).ok_or(LsaError::FlashReadError)?;

        // Check that all requested bit transitions are valid before writing.
        // Flash can only transition bits from 1 to 0.
        if flash_page.iter().zip(page_buffer).any(|(&existing, &byte)| (existing & byte) != byte) {
            return Err(LsaError::FlashWriteError);
        }
        let physical_offset = self.bank_start.checked_add(log_offset).ok_or(LsaError::OffsetOverflow)?;
        let physical_offset = u32::try_from(physical_offset).map_err(|_| LsaError::FlashOutOfBounds)?;
        self.flash.blocking_write(physical_offset, page_buffer).map_err(|_| LsaError::FlashWriteError)?;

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
        let physical_page_start = self.bank_start.checked_add(page_start).ok_or(LsaError::FlashOutOfBounds)?;
        let physical_page_start = u32::try_from(physical_page_start).map_err(|_| LsaError::FlashOutOfBounds)?;
        self.flash.blocking_read(physical_page_start, &mut page_buffer).map_err(|_| LsaError::FlashReadError)?;
        let byte = page_buffer[byte_offset];
        let byte_cleared = byte & LIVE_BIT_MASK;
        // Only write the page if the live bit was changed.
        if byte != byte_cleared {
            page_buffer[byte_offset] = byte_cleared;
            self.flash.blocking_write(physical_page_start, &page_buffer).map_err(|_| LsaError::FlashWriteError)?;
        }

        Ok(())
    }

    fn erase_sector(&mut self, log_offset: usize) -> Result<(), LsaError> {
        const BYTE_ERASED: u8 = 0xFF;
        let sector_start = (log_offset / Self::SECTOR_SIZE) * Self::SECTOR_SIZE;

        let mut sector_buffer = [BYTE_ERASED; Self::SECTOR_SIZE];

        let physical_sector_start = sector_start.checked_add(self.bank_start).ok_or(LsaError::FlashOutOfBounds)?;
        let sector_start = u32::try_from(physical_sector_start).map_err(|_| LsaError::FlashOutOfBounds)?;
        self.flash.blocking_read(sector_start, &mut sector_buffer).map_err(|_| LsaError::FlashReadError)?;
        // Don't erase an already-erased sector.
        if sector_buffer.iter().all(|&byte| byte == BYTE_ERASED) {
            return Ok(());
        }
        let sector_end = sector_start.checked_add(RP_SECTOR_SIZE_U32).ok_or(LsaError::FlashOutOfBounds)?;
        self.flash.blocking_erase(sector_start, sector_end).map_err(|_| LsaError::FlashEraseError)?;

        Ok(())
    }
}
