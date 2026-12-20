use super::{CrcDvbS2, FlashStorage, Key, LsaError, LsaReader, LsaWriter, RecordHeader};

impl<F, const PAGE_SIZE: usize> LsaWriter<F, PAGE_SIZE>
where
    F: FlashStorage,
{
    /// # Errors
    pub fn erase_flash_log(&mut self) -> Result<(), LsaError> {
        let mut offset = 0;
        while offset < self.flash_storage.log().len() {
            self.erase_sector(offset)?;
            offset += Self::SECTOR_SIZE;
        }
        Ok(())
    }

    /// # Errors
    pub fn collect_garbage_and_swap_banks(&mut self, dst: &mut LsaWriter<F, PAGE_SIZE>) -> Result<(), LsaError> {
        let current_generation = LsaReader::read_sentinel_generation(self.flash_storage.log()).unwrap_or(1);

        dst.erase_flash_log()?;

        _ = self.perform_garbage_collection(dst, current_generation)?;
        Ok(())
    }

    /// Compacts an N-sector dirty log, writing live records sequentially into a clean destination flash region.
    ///
    /// # Errors
    /// Returns error if there is a parsing error.
    pub fn perform_garbage_collection(
        &mut self,
        dst: &mut LsaWriter<F, PAGE_SIZE>,
        current_generation: u32,
    ) -> Result<usize, LsaError> {
        // Note, this code is still under development.
        // TODO: currently garbage collection copies all live records, should be changed not to copy duplicate keys.
        const ERASED_BYTE: u8 = 0xFF;
        const LIVE_BIT_MASK: u8 = 0x7F;

        let mut page_buffer = [ERASED_BYTE; PAGE_SIZE];

        // Write the sentinel record with the CRC and the payload set to all 0xFF.
        // This will fail the CRC check and so won't register as a valid sentinel.
        // We set the CRC and generation after the the old log has been copied successfully.
        page_buffer[0..2].copy_from_slice(&Key::SENTINEL.to_be_bytes());
        // Set the length
        page_buffer[2] = (LsaReader::SENTINEL_PAYLOAD_SIZE_U8 + 1) | LsaReader::USE_CRC;
        page_buffer[3..8].fill(ERASED_BYTE);

        let mut dst_flash_offset = 0;
        let mut dst_cursor = LsaReader::SENTINEL_RECORD_SIZE;

        let dst_max_offset = dst.flash_storage.log().len();

        // Skip the existing sentinel.
        let mut src_cursor = 0;

        let (key, _k_size) =
            RecordHeader::key_decode(self.flash_storage.log(), 0).map_err(|_| LsaError::InvalidRecordKey)?;
        if self.flash_storage.log().len() >= LsaReader::SENTINEL_RECORD_SIZE && key == Key::SENTINEL {
            src_cursor += LsaReader::SENTINEL_RECORD_SIZE;
        }

        // Flush a complete destination page.
        let flush_page = |dst: &mut LsaWriter<F, PAGE_SIZE>,
                          offset: &mut usize,
                          buffer: &[u8; PAGE_SIZE],
                          max_offset: usize|
         -> Result<(), LsaError> {
            let end = offset.checked_add(PAGE_SIZE).ok_or(LsaError::FlashMemoryFull)?;
            if end > max_offset {
                return Err(LsaError::FlashMemoryFull);
            }
            dst.write_page(*offset, buffer)?;
            *offset = end;
            Ok(())
        };

        // Scan source records.
        while src_cursor < self.flash_storage.log().len() {
            // An erased key marks the end of the log.
            if self.flash_storage.log()[src_cursor] == ERASED_BYTE {
                break;
            }
            let (key, k_size) = RecordHeader::key_decode(self.flash_storage.log(), src_cursor)
                .map_err(|_| LsaError::InvalidRecordKey)?;
            let header_pos = src_cursor.checked_add(k_size).ok_or(LsaError::ReadPastEndOfLog)?;
            if header_pos >= self.flash_storage.log().len() {
                return Err(LsaError::ReadPastEndOfLog);
            }
            let l_size = RecordHeader::l_size(self.flash_storage.log()[header_pos]);
            let header_size = k_size + l_size;
            let header_end = src_cursor.checked_add(header_size).ok_or(LsaError::ReadPastEndOfLog)?;
            if header_end > self.flash_storage.log().len() {
                return Err(LsaError::ReadPastEndOfLog);
            }
            let payload_size = if l_size == 1 {
                usize::from(self.flash_storage.log()[header_pos])
            } else {
                let bytes =
                    [self.flash_storage.log()[header_pos] & LIVE_BIT_MASK, self.flash_storage.log()[header_pos + 1]];
                usize::from(u16::from_be_bytes(bytes) + 128)
            };

            let record_size = header_size.checked_add(payload_size).ok_or(LsaError::ReadPastEndOfLog)?;
            let src_record_end = src_cursor.checked_add(record_size).ok_or(LsaError::ReadPastEndOfLog)?;
            if src_record_end > self.flash_storage.log().len() {
                return Err(LsaError::ReadPastEndOfLog);
            }

            // Copy live records, allowing them to span pages.
            if (key & Key::LIVE_BIT_MASK) != 0 {
                let mut record_offset = src_cursor;
                let mut remaining = record_size;

                while remaining > 0 {
                    let available = PAGE_SIZE - dst_cursor;
                    let copy_size = remaining.min(available);

                    let src_end = record_offset + copy_size;
                    let dst_end = dst_cursor + copy_size;

                    page_buffer[dst_cursor..dst_end].copy_from_slice(&self.flash_storage.log()[record_offset..src_end]);

                    record_offset = src_end;
                    dst_cursor = dst_end;
                    remaining -= copy_size;

                    // Flush whenever the page is full.
                    if dst_cursor == PAGE_SIZE {
                        flush_page(dst, &mut dst_flash_offset, &page_buffer, dst_max_offset)?;

                        dst_cursor = 0;
                        page_buffer.fill(ERASED_BYTE);
                    }
                }
            }
            src_cursor = src_record_end;
        }

        // Flush the final partially filled page.
        if dst_cursor > 0 {
            flush_page(dst, &mut dst_flash_offset, &page_buffer, dst_max_offset)?;
        }

        // Now the copy is complete, we can write the new generation and its CRC to the sentinel record.
        // So the destination bank will be recognized
        let new_generation_bytes = current_generation.wrapping_add(1).to_be_bytes();
        let crc = CrcDvbS2::calculate(&new_generation_bytes);
        page_buffer[..PAGE_SIZE].copy_from_slice(&self.flash_storage.log()[..PAGE_SIZE]);
        page_buffer[3] = crc;
        page_buffer[4..8].copy_from_slice(&new_generation_bytes);
        dst.write_page(0, &page_buffer)?;

        Ok(dst_flash_offset)
    }
}

#[cfg(test)]
mod test_traits {

    //use super::*;
    //fn is_enum_err<T: Sized + Send + Sync + Unpin + Eq + PartialEq>() {}

    #[test]
    fn normal_types() {}
}
