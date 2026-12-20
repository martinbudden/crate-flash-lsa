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
}
