use crate::LsaError;

/// Flash storage abstraction.
pub trait FlashStorage {
    /// Writeable unit.
    const PAGE_SIZE: usize;
    /// Erasable unit.
    const SECTOR_SIZE: usize;

    /// Size of the flash, in bytes.
    fn capacity(&self) -> usize;

    /// Memory mapped log of the underlying flash.
    fn log(&self) -> &[u8];

    /// Writes page to flash.
    /// # Errors
    fn write_page(&mut self, log_offset: usize, page_buffer: &[u8]) -> Result<(), LsaError>;

    /// Clears the live bit (bit-7) at `log_offset`.
    /// # Errors
    fn clear_live_bit(&mut self, log_offset: usize) -> Result<(), LsaError>;

    /// Erases a sector by setting all bytes to `0xFF`.
    /// # Errors
    fn erase_sector(&mut self, log_offset: usize) -> Result<(), LsaError>;
}
