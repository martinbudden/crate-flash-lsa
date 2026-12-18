use super::{Key, LsaError, LsaReader, LsaWriter, RecordHeader};

impl<'a> LsaWriter<'a> {
    /// # Errors
    pub fn erase_flash_log(&mut self) -> Result<(), LsaError> {
        let mut offset = 0;
        while offset < self.log.len() {
            self.erase_flash_sector(offset)?;
            offset += Self::SECTOR_SIZE;
        }
        Ok(())
    }

    /// # Errors
    pub fn collect_garbage_and_swap_banks(&mut self, dst: &'a mut LsaWriter<'a>) -> Result<&'a [u8], LsaError> {
        let current_generation = LsaReader::read_sentinel_generation(self.log).unwrap_or(1);
        #[allow(clippy::cast_possible_truncation)]
        let dst_bank_sector_count = dst.log.len() / Self::SECTOR_SIZE;

        dst.erase_flash_log()?;

        _ = self.perform_garbage_collection(dst.bank_offset, dst_bank_sector_count, current_generation)?;

        Ok(dst.log)
    }
}

impl LsaWriter<'_> {
    /// Compacts an N-sector dirty log, writing live records sequentially
    /// into a clean destination flash region.
    ///
    /// * `dirty_log`: The entire multi-sector input slice mapped from flash.
    /// * `clean_bank_offset`: The start hardware flash address of the clean destination.
    /// * `max_clean_sectors`: Total number of sectors allocated for the destination bank.
    ///
    /// # Errors
    /// Returns error if there is a parsing error.
    pub fn perform_garbage_collection(
        &mut self,
        dst_bank_offset: usize,
        dst_bank_sector_count: usize,
        current_generation: u32,
    ) -> Result<usize, LsaError> {
        // TODO erase the clean bank.

        let mut page_buffer = [0u8; Self::PAGE_SIZE];

        // Write the sentinel record, increasing the generation by 1.
        page_buffer[0..2].copy_from_slice(&Key::SENTINEL.to_be_bytes());
        page_buffer[2] = LsaReader::SENTINEL_KEY_SIZE_U8;
        page_buffer[3..7].copy_from_slice(&current_generation.wrapping_add(1).to_be_bytes());
        page_buffer[7] = 0xFF; // filler

        let mut dst_flash_offset = dst_bank_offset;

        let dst_max_offset = dst_bank_offset + dst_bank_sector_count * Self::SECTOR_SIZE;

        // Step over the SENTINEL record in the old log, if there is one.
        let mut src_cursor = 0;
        if self.log.len() > LsaReader::SENTINEL_RECORD_SIZE {
            let key = Key::from_log_cursor(self.log, src_cursor);
            if key == Key::SENTINEL {
                src_cursor += LsaReader::SENTINEL_RECORD_SIZE;
            }
        }

        // Walk through the old log.
        let mut dst_cursor = LsaReader::SENTINEL_RECORD_SIZE; // Start packing user records after the sentinel
        while src_cursor <= self.log.len() {
            let key = Key::from_log_cursor(self.log, src_cursor);
            let k_size = RecordHeader::k_size(self.log[src_cursor]);
            let l_size = RecordHeader::l_size(self.log[src_cursor + k_size]);
            if src_cursor + l_size > self.log.len() {
                return Err(LsaError::ReadPastEndOfLog);
            }

            let payload_size = if l_size == 1 {
                self.log[src_cursor + k_size] as usize
            } else {
                let bytes = [self.log[src_cursor + k_size] & 0x7F, self.log[src_cursor + k_size + 1]];
                (u16::from_be_bytes(bytes) + 128) as usize
            };

            let record_size = k_size + l_size + payload_size;
            if src_cursor + record_size > self.log.len() {
                return Err(LsaError::ReadPastEndOfLog);
            }

            // Stop early if we hit unwritten padding at the end of the log
            if key == Key::ERASED_FLASH_WORD {
                break;
            }

            // If the record is live, then copy it to the new log.
            if (key & Key::LIVE_BIT_MASK) != 0 {
                // Check if this record will overflow the RAM staging sector
                if dst_cursor + record_size > Self::SECTOR_SIZE {
                    // Safety check: Do we have another clean sector left to write to?
                    if dst_flash_offset >= dst_max_offset {
                        return Err(LsaError::FlashMemoryFull); // Live data outgrew target bank size
                    }

                    // Write the full page buffer to physical flash
                    self.write_page_to_flash(dst_flash_offset, &page_buffer)?;

                    // Advance our hardware flash pointers and clear the page buffer
                    dst_flash_offset += Self::SECTOR_SIZE;
                    dst_cursor = 0;
                    page_buffer.fill(0xFF); // Reset page buffer to erased flash values
                }

                // Copy the live record into the page buffer
                let src_bytes = &self.log[src_cursor..(src_cursor + record_size)];
                page_buffer[dst_cursor..dst_cursor + record_size].copy_from_slice(src_bytes);
                dst_cursor += record_size;
            }

            src_cursor += record_size;
        }

        // Write any remaining live data left in the page buffer
        if dst_cursor > 0 {
            if dst_flash_offset >= dst_max_offset {
                return Err(LsaError::FlashWriteError);
            }
            self.write_page_to_flash(dst_flash_offset, &page_buffer)?;
            dst_flash_offset += Self::PAGE_SIZE;
        }

        // Return the total physical flash space consumed by the new compacted log
        let total_bytes_written = dst_flash_offset - dst_bank_offset;
        Ok(total_bytes_written)
    }
}

#[cfg(test)]
mod test_traits {

    //use super::*;
    //fn is_enum_err<T: Sized + Send + Sync + Unpin + Eq + PartialEq>() {}

    #[test]
    fn normal_types() {}
}
