use super::{CrcDvbS2, FlashStorage, Key, LsaError, LsaReader, LsaWriter, PAGE_SIZE, RecordHeader, SECTOR_SIZE};

impl<F> LsaWriter<F>
where
    F: FlashStorage,
{
    /// # Errors
    pub fn erase_flash_log(&mut self) -> Result<(), LsaError> {
        let mut offset = 0;
        while offset < self.flash_storage.log().len() {
            self.erase_sector(offset)?;
            offset += SECTOR_SIZE;
        }
        Ok(())
    }

    /// # Errors
    pub fn collect_garbage_and_swap_banks(&mut self, dst: &mut LsaWriter<F>) -> Result<(), LsaError> {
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
        dst: &mut LsaWriter<F>,
        current_generation: u32,
    ) -> Result<usize, LsaError> {
        // Only the newest live record for each key is copied.
        const ERASED_BYTE: u8 = 0xFF;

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

        let src_log = self.flash_storage.log();
        // Skip the existing sentinel.
        let mut src_cursor = 0;
        if src_log.len() >= 2 {
            let (key, _) = RecordHeader::key_decode(src_log, 0).map_err(|_| LsaError::InvalidRecordKey)?;
            if key == Key::SENTINEL {
                if src_log.len() < LsaReader::SENTINEL_RECORD_SIZE {
                    return Err(LsaError::InvalidRecordKey);
                }
                src_cursor = LsaReader::SENTINEL_RECORD_SIZE;
            }
        }

        // Flush a complete destination page.
        let flush_page = |dst: &mut LsaWriter<F>,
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
        while src_cursor < src_log.len() {
            // An erased key marks the end of the log.
            let hdr = RecordHeader::read_header(src_log, src_cursor)?;
            // Stop at unwritten flash, retaining any record already found.
            if hdr.key == Key::ERASED_FLASH_WORD {
                break;
            }
            let next_cursor = hdr.payload_data_end;
            // Copy live records, allowing them to span pages.
            if (hdr.key & Key::LIVE_BIT_MASK) != 0 && hdr.is_committed && hdr.crc_ok {
                // Check if there is another record with the same key, if there is, then this is a dead record and we shouldn't copy it.
                match LsaReader::find_record(src_log, hdr.key, next_cursor) {
                    Ok(Some(_)) => {
                        // A later matching record exists.
                        src_cursor = next_cursor;
                        continue;
                    }
                    Ok(None) => {
                        // This is the newest matching record.
                    }
                    Err(e) => return Err(e),
                } // This is the only remaining record with this key, so copy it.
                let mut record_offset = src_cursor;
                let mut remaining = hdr.payload_data_end - src_cursor;

                while remaining > 0 {
                    let available = PAGE_SIZE - dst_cursor;
                    let copy_size = remaining.min(available);

                    let src_end = record_offset + copy_size;
                    let dst_end = dst_cursor + copy_size;

                    page_buffer[dst_cursor..dst_end].copy_from_slice(&src_log[record_offset..src_end]);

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
            src_cursor = next_cursor;
        }

        // Flush the final partially filled page.
        if dst_cursor > 0 {
            flush_page(dst, &mut dst_flash_offset, &page_buffer, dst_max_offset)?;
        }

        // Now the copy is complete, we can write the new generation and its CRC to the sentinel record.
        // So the destination bank will be recognized
        // Note: we can do this because bytes 3..8 of the destination log were set to 0xFF,
        // so we are only flipping bits from 1 to 0.
        let new_generation = {
            const GENERATION_MASK: u32 = 0x00FF_FFFF;
            current_generation.wrapping_add(1) & GENERATION_MASK
        };
        let new_generation_bytes = new_generation.to_be_bytes();
        let crc = CrcDvbS2::calculate(&new_generation_bytes);
        page_buffer[..PAGE_SIZE].copy_from_slice(&dst.flash_storage.log()[..PAGE_SIZE]);
        page_buffer[3] = RecordHeader::COMMITTED;
        page_buffer[4] = crc;
        // we discard the top byte of generation_bytes, this restricts the maximum value of generation to 0x0FFF (16,777,215)
        page_buffer[5] = new_generation_bytes[1];
        page_buffer[6] = new_generation_bytes[2];
        page_buffer[7] = new_generation_bytes[3];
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
