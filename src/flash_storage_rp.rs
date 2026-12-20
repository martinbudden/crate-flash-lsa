#![cfg(feature = "rp")]
use super::LsaError;

use embassy_rp::flash::{Blocking, Flash, Instance};

/*
The calling application can set up flash as follows:
   let peripherals = embassy_rp::init(Default::default());
   let flash = Flash::<_, Blocking, PHYSICAL_FLASH_SIZE>::new_blocking(peripherals.FLASH);
   let storage = FlashStorageRp::new(flash, 32 * 1024, 256 * 1024)?;
*/

const RP_PAGE_SIZE: usize = 256;
const RP_SECTOR_SIZE: usize = 4096;
const RP_SECTOR_SIZE_U32: u32 = 4096;
const XIP_BASE: usize = 0x1000_0000;

/// Raspberry Pi Pico flash storage.
#[allow(missing_debug_implementations)]
pub struct RpFlash<'a, T: Instance, const PHYSICAL_FLASH_SIZE: usize> {
    flash: Flash<'a, T, Blocking, PHYSICAL_FLASH_SIZE>,
    log_size: usize,
    log_offset: usize,
}

impl<'a, T: Instance, const PHYSICAL_FLASH_SIZE: usize> RpFlash<'a, T, PHYSICAL_FLASH_SIZE> {
    /// Constructor.
    /// # Errors
    pub fn new(
        flash: Flash<'a, T, Blocking, PHYSICAL_FLASH_SIZE>,
        log_size: usize,
        log_offset: usize,
    ) -> Result<Self, LsaError> {
        if log_size == 0 {
            return Err(LsaError::InvalidFlashStorage);
        }

        if !log_offset.is_multiple_of(RP_SECTOR_SIZE) || !log_size.is_multiple_of(RP_SECTOR_SIZE) {
            return Err(LsaError::InvalidFlashStorage);
        }

        let log_end = log_offset.checked_add(log_size).ok_or(LsaError::InvalidFlashStorage)?;

        if log_end > PHYSICAL_FLASH_SIZE {
            return Err(LsaError::InvalidFlashStorage);
        }

        Ok(Self { flash, log_size, log_offset })
    }
}

#[allow(unused)]
impl<T: Instance, const PHYSICAL_FLASH_SIZE: usize> RpFlash<'_, T, PHYSICAL_FLASH_SIZE> {
    const PAGE_SIZE: usize = RP_PAGE_SIZE;
    const SECTOR_SIZE: usize = RP_SECTOR_SIZE;

    fn log(&self) -> &[u8] {
        let address = XIP_BASE + self.log_offset;

        // SAFETY:
        // - The constructor verifies that the requested range is within flash.
        // - RP flash is memory-mapped through the XIP address space.
        // - The returned reference is tied to &self.
        // - Flash must not be modified while this reference is in use.
        unsafe { core::slice::from_raw_parts(address as *const u8, self.log_size) }
    }

    fn capacity(&self) -> usize {
        self.log_size
    }

    /// # Errors
    fn write_page(&mut self, log_offset: usize, page_buffer: &[u8]) -> Result<(), LsaError> {
        if !log_offset.is_multiple_of(RP_PAGE_SIZE) || page_buffer.len() != Self::PAGE_SIZE {
            return Err(LsaError::FlashUnaligned);
        }

        let page_range = log_offset..log_offset + page_buffer.len();

        let flash_page = self.log().get(page_range).ok_or(LsaError::FlashReadError)?;

        // Check that all requested bit transitions are valid before writing.
        // Flash can only transition bits from 1 to 0.
        if flash_page.iter().zip(page_buffer).any(|(&existing, &new)| (existing & new) != new) {
            return Err(LsaError::FlashWriteError);
        }
        let physical_offset = self.log_offset.checked_add(log_offset).ok_or(LsaError::OffsetOverflow)?;
        let physical_offset = u32::try_from(physical_offset).map_err(|_| LsaError::FlashOutOfBounds)?;
        self.flash.blocking_write(physical_offset, page_buffer).map_err(|_| LsaError::FlashWriteError)?;

        Ok(())
    }

    /// Clears the live bit (bit-7) at `log_offset`.
    /// # Errors
    /// Returns an error if the offset is outside the flash region.
    fn clear_live_bit(&mut self, log_offset: usize) -> Result<(), LsaError> {
        const LIVE_BIT_MASK: u8 = 0x7F;

        if log_offset >= self.log_size {
            return Err(LsaError::WritePastEndOfLog);
        }
        // Find the start of the page that contains log_offset.
        let page_start = (log_offset / RP_PAGE_SIZE) * RP_PAGE_SIZE;
        let byte_offset = log_offset - page_start;

        let mut page_buffer = [0u8; RP_PAGE_SIZE];
        let physical_page_start = self.log_offset.checked_add(page_start).ok_or(LsaError::FlashOutOfBounds)?;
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

    /// Erases the sector containing the specified offset.
    ///
    /// # Errors
    /// Returns an error if the sector is unaligned or outside the flash region.
    fn erase_sector(&mut self, log_offset: usize) -> Result<(), LsaError> {
        const BYTE_ERASED: u8 = 0xFF;
        let sector_start = (log_offset / RP_SECTOR_SIZE) * RP_SECTOR_SIZE;

        let mut sector_buffer = [BYTE_ERASED; RP_SECTOR_SIZE];

        let physical_sector_start = sector_start.checked_add(self.log_offset).ok_or(LsaError::FlashOutOfBounds)?;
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
