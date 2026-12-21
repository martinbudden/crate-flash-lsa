#![cfg(feature = "std")]
use embedded_storage::nor_flash::{ErrorType, MultiwriteNorFlash, NorFlash, NorFlashErrorKind, ReadNorFlash};

use super::FlashStorage;

/// Minimum writable size.
pub const PAGE_SIZE: usize = 256;
/// Minimum erasable size.
pub const SECTOR_SIZE: usize = 4096;

/// std representation of flash storage, for test purposes.
#[allow(unused)]
#[derive(Debug)]
pub struct MockFlash<'a> {
    pub(crate) log: &'a mut [u8],
}

#[allow(unused)]
impl<'a> MockFlash<'a> {
    /// Constructor.
    pub fn new(log: &'a mut [u8]) -> Self {
        Self { log }
    }
}

impl ErrorType for MockFlash<'_> {
    type Error = NorFlashErrorKind;
}

impl ReadNorFlash for MockFlash<'_> {
    const READ_SIZE: usize = 1;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), NorFlashErrorKind> {
        let offset = offset as usize;
        let end = offset + bytes.len();

        bytes.copy_from_slice(self.log.get(offset..end).ok_or(NorFlashErrorKind::OutOfBounds)?);

        Ok(())
    }

    fn capacity(&self) -> usize {
        self.log.len()
    }
}

impl NorFlash for MockFlash<'_> {
    const WRITE_SIZE: usize = PAGE_SIZE;
    const ERASE_SIZE: usize = SECTOR_SIZE;

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        let offset = offset as usize;

        // Check alignment.
        if !offset.is_multiple_of(Self::WRITE_SIZE) || !bytes.len().is_multiple_of(Self::WRITE_SIZE) {
            return Err(NorFlashErrorKind::NotAligned);
        }

        // Check bounds without risking integer overflow.
        if offset > self.log.len() || bytes.len() > self.log.len() - offset {
            return Err(NorFlashErrorKind::OutOfBounds);
        }

        let end = offset + bytes.len();
        let flash_bytes = &mut self.log[offset..end];

        // Check that all requested bit transitions are valid.
        // NOR flash can only transition bits from 1 to 0.
        if flash_bytes.iter().zip(bytes).any(|(&existing, &new)| (existing & new) != new) {
            return Err(NorFlashErrorKind::Other);
        }

        // Perform the write.
        for (existing, &new) in flash_bytes.iter_mut().zip(bytes) {
            *existing &= new;
        }

        Ok(())
    }

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
        let from = from as usize;
        let to = to as usize;

        // Check alignment.
        if !from.is_multiple_of(Self::ERASE_SIZE) || !to.is_multiple_of(Self::ERASE_SIZE) {
            return Err(NorFlashErrorKind::NotAligned);
        }

        // Check bounds.
        if from > to || to > self.log.len() {
            return Err(NorFlashErrorKind::OutOfBounds);
        }

        // Erase the requested range.
        self.log[from..to].fill(0xFF);

        Ok(())
    }
}

impl MultiwriteNorFlash for MockFlash<'_> {}

impl FlashStorage for MockFlash<'_> {
    /// Offset of log from start of flash.
    fn log_offset(&self) -> usize {
        0
    }

    fn log(&self) -> &[u8] {
        self.log
    }
}
