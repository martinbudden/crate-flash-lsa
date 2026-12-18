/// Flash storage abstraction.
pub trait FlashStorage {
    /// Error type.
    type Error;

    /// Writeable unit.
    const PAGE_SIZE: usize;
    /// Erasable unit.
    const SECTOR_SIZE: usize;

    /// Writes page to flash.
    /// # Errors
    fn write_page(&mut self, log_offset: usize, page_buffer: &[u8]) -> Result<(), Self::Error>;
    /// Clears the live bit (bit-7) at `log_offset`.
    /// # Errors
    fn clear_live_bit(&mut self, log_offset: usize) -> Result<(), Self::Error>;
    /// Erases a sector by setting all bytes to `0xFF`.
    /// # Errors
    fn erase_sector(&mut self, log_offset: usize) -> Result<(), Self::Error>;
}
