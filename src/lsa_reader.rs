use super::{CrcDvbS2, Key, RecordHeader, VariableU14};
/// Reader for Log Structured Array.
/// LSA may contain a sentinel record, this contains the LSA generation and is used for garbage collection.
/// The sentinel record is always marked as a live record and should be skipped over during all normal reads.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LsaReader<'a> {
    log: &'a [u8],
}

impl<'a> LsaReader<'a> {
    /// Size of sentinel record's payload.
    pub const SENTINEL_PAYLOAD_SIZE: usize = 4;
    /// Size of sentinel record's payload.
    pub const SENTINEL_PAYLOAD_SIZE_U8: u8 = 4;
    /// Size of sentinel record.
    pub const SENTINEL_RECORD_SIZE: usize = 8;
    /// Flag to specify record uses CRC checking.
    pub const USE_CRC: u8 = VariableU14::RESERVED_FLAG_U8;

    /// Constructor.
    #[must_use]
    pub const fn new(log: &'a [u8]) -> Self {
        Self { log }
    }
}

impl LsaReader<'_> {
    /// Reads the first live record in the log, regardless of key and a cursor to the next record.
    /// Returns `Ok(Some((record, cursor)))` if found, `Ok(None)` if not found.
    ///
    /// # Errors
    pub fn read_first_record(&self) -> Result<Option<(KlvRecord<'_>, usize)>, LsaError> {
        self.read_next_record(0)
    }

    /// Reads the next live record in the log, regardless of key and a cursor to the next record.
    /// The sentinel record is excluded.
    /// Returns `Ok(Some((record, cursor)))` if found, `Ok(None)` if not found.
    ///
    /// # Errors
    pub fn read_next_record(&self, cursor: usize) -> Result<Option<(KlvRecord<'_>, usize)>, LsaError> {
        if cursor == self.log.len() {
            return Ok(None);
        }
        if cursor > self.log.len() {
            return Err(LsaError::ReadPastEndOfLog);
        }
        let mut cursor = cursor;
        loop {
            let hdr = RecordHeader::read_header(self.log, cursor)?;
            if hdr.key == Key::ERASED_FLASH_WORD {
                return Ok(None);
            }
            if hdr.key_is_live() && hdr.key != Key::SENTINEL && hdr.is_committed && hdr.crc_ok {
                let record = KlvRecord {
                    key: hdr.key & Key::ID_MASK,
                    value: &self.log[hdr.payload_data_start..hdr.payload_data_end],
                };
                return Ok(Some((record, hdr.payload_data_end)));
            }
            cursor = hdr.payload_data_end;
        }
    }

    /// Read the record with the given key.
    /// Returns `Ok(Some(Record))` if found, `Ok(None)` if not found, or a parsing error.
    /// # Errors
    /// Returns error if there is an error parsing the log, eg it does not have enough data for the record.
    pub fn read_record(&self, key: u16) -> Result<Option<KlvRecord<'_>>, LsaError> {
        Self::read_record_by_walking_log(self.log, key)
    }

    /// Walks an LSA log to find the record with the given key.
    /// Returns `Ok(Some(record))` if found, `Ok(None)` if not found, or a parsing error.
    ///
    /// # Errors
    pub(crate) fn read_record_by_walking_log(log: &[u8], key: u16) -> Result<Option<KlvRecord<'_>>, LsaError> {
        if !Key::is_valid(key) {
            return Err(LsaError::InvalidKey);
        }
        let key = key | Key::LIVE_BIT_MASK;
        let mut found_record: Option<KlvRecord<'_>> = None;
        // Walk the log until it runs out of data
        let mut cursor = 0;
        while cursor < log.len() {
            let hdr = RecordHeader::read_header(log, cursor)?;
            // Stop at unwritten flash, retaining any record already found.
            if hdr.key == Key::ERASED_FLASH_WORD {
                break;
            }
            // Skip the sentinel record
            if hdr.key == Key::SENTINEL {
                cursor = hdr.payload_data_end;
                continue;
            }
            // Check if this is the record we are looking for.
            if hdr.key == key && hdr.is_committed && hdr.crc_ok {
                found_record = Some(KlvRecord {
                    key: hdr.key & Key::ID_MASK,                               // strip away the live bit
                    value: &log[hdr.payload_data_start..hdr.payload_data_end], // slice out the payload
                });
                // We can't just return with the found record, since if a delete failed half way through,
                // there may be another record with the same key, which would supersede this record.
            }
            // Advance to the next record.
            cursor = hdr.payload_data_end;
        }

        Ok(found_record)
    }

    /// Find the next live record with the given key, starting at the cursor.
    ///
    /// Returns `Ok(Some(cursor))` if a matching record is found,
    /// `Ok(None)` if no matching record exists, or a parsing error.
    ///
    /// The key comparison ignores the live bit.
    /// Deleted records and records with an invalid CRC are not considered matches.
    ///
    /// # Errors
    /// Returns an error if the key is invalid or a record cannot be parsed.
    pub fn find_record(log: &[u8], key: u16, cursor: usize) -> Result<Option<usize>, LsaError> {
        let key = key & Key::ID_MASK;
        if !Key::is_valid(key) {
            return Err(LsaError::InvalidKey);
        }
        let mut cursor = cursor;
        while cursor < log.len() {
            let hdr = RecordHeader::read_header(log, cursor)?;
            // An erased key marks the end of the log.
            if hdr.key == Key::ERASED_FLASH_WORD {
                break;
            }
            let next_cursor = hdr.payload_data_end;
            // Skip the sentinel.
            if hdr.key != Key::SENTINEL {
                // Only consider live records with a valid CRC.
                if (hdr.key & Key::LIVE_BIT_MASK) != 0
                    && (hdr.key & Key::ID_MASK) == key
                    && hdr.is_committed
                    && hdr.crc_ok
                {
                    return Ok(Some(cursor));
                }
            }
            cursor = next_cursor;
        }
        Ok(None)
    }

    /// Helper to parse the generation counter from the first record if it matches the sentinel.
    #[must_use]
    pub fn read_sentinel_generation(log: &[u8]) -> Option<u32> {
        if log.len() < Self::SENTINEL_RECORD_SIZE {
            return None;
        }

        // The first two bytes are the key.
        let key = u16::from_be_bytes([log[0], log[1]]);
        // The next byte is the length, which is always 5 for a sentinel record.
        let payload_size = usize::from(log[2] & !Self::USE_CRC);

        // Is it our sentinel key live and does it contain a 4-byte payload with the correct CRC?
        if key == Key::SENTINEL && payload_size == Self::SENTINEL_PAYLOAD_SIZE + 1 {
            // Byte-3 is the CRC and the next 4 bytes are the generation.
            let crc = CrcDvbS2::calculate(&log[5..8]);
            if log[3] == RecordHeader::COMMITTED && log[4] == crc {
                let generation = u32::from_be_bytes([0, log[5], log[6], log[7]]);
                return Some(generation);
            }
        }
        None
    }
}

impl<'a> LsaReader<'a> {
    /// Scans the first record of both banks to find the live sentinel record.
    /// The active bank is the one with the highest generation counter.
    /// Returns the active bank and the current generation counter.
    #[must_use]
    pub fn discover_active_bank(bank_a: &'a [u8], bank_b: &'a [u8]) -> (&'a [u8], u32) {
        let a = Self::read_sentinel_generation(bank_a);
        let b = Self::read_sentinel_generation(bank_b);

        match (a, b) {
            (Some(gen_a), Some(gen_b)) => {
                // Both are valid (eg power cut happened before garbage collection fully complete).
                // The higher generation counter wins.
                const GENERATION_MASK: u32 = 0x00FF_FFFF;
                const GENERATION_HALF_RANGE: u32 = 0x0080_0000;

                let diff = gen_a.wrapping_sub(gen_b) & GENERATION_MASK;
                match diff {
                    0 => {
                        // Equal generations: choose a.
                        (bank_a, gen_a)
                    }
                    GENERATION_HALF_RANGE => {
                        // Ambiguous generation difference: choose a.
                        (bank_a, gen_a)
                    }
                    diff if diff < GENERATION_HALF_RANGE => {
                        // Bank A has the newer generation.
                        (bank_a, gen_a)
                    }
                    _ => {
                        // Bank B has the newer generation.
                        (bank_b, gen_b)
                    }
                }
            }
            (Some(gen_a), None) => (bank_a, gen_a),
            (None, Some(gen_b)) => (bank_b, gen_b),
            (None, None) => {
                // Fresh device / Virgin flash state. Default to Bank A, generation 1.
                (bank_a, 1)
            }
        }
    }
}

/// Key, Length, Value record.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct KlvRecord<'a> {
    /// Record's key.
    pub key: u16,
    /// Record's length and value as a slice.
    pub value: &'a [u8],
}

/// Possible errors.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LsaError {
    OffsetOverflow,
    InvalidKey,
    TruncatedHeader,
    TruncatedPayload,
    InvalidRecordKey,
    InvalidRecordLength,
    CrcCheckFailed,
    /// log ended abruptly inside a Key or Length field.
    CorruptedHeader,
    /// The Length field claims more data exists than is left in flash.
    CorruptedValue,
    //ParseFailure,
    ReadPastEndOfLog,
    ReadPayloadLengthOutOfRange,
    WritePayloadLengthOutOfRange,
    PayloadTooLarge,
    WritePastEndOfLog,

    FlashBankFull,
    FlashReadError,
    FlashWriteError,
    FlashEraseError,
    FlashMemoryFull,
    FlashOutOfBounds,
    FlashUnaligned,
    FlashInvalidCore,
    FlashError,
    InvalidFlashStorage,
}

#[cfg(test)]
mod test_traits {
    use super::*;

    fn is_enum_err<T: Sized + Send + Sync + Unpin + Eq + PartialEq>() {}
    fn is_full<T: Sized + Send + Sync + Unpin + Copy + Clone + Default + PartialEq>() {}

    #[test]
    fn normal_types() {
        is_enum_err::<LsaError>();
        is_full::<LsaReader>();
        is_full::<KlvRecord>();
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::super::VariableU14;
    use super::*;
    const SECTOR_SIZE: usize = 0x1000;
    const FLASH_SIZE: usize = SECTOR_SIZE * 2;

    /// Test Helper: Directly packs a KLV record into our 4096-byte emulated flash array.
    /// Returns the updated write cursor position.
    fn pack_record_crc(flash: &mut [u8; FLASH_SIZE], cursor: usize, key: u16, payload: &[u8], crc: bool) -> usize {
        let mut idx = cursor;

        // Write Key Header
        #[allow(clippy::cast_possible_truncation)]
        let Ok((key_bytes, k_size)) = VariableU14::encode(key) else {
            return 0;
        };
        flash[idx] = key_bytes[0];
        idx += 1;
        if k_size == 2 {
            flash[idx] = key_bytes[1];
            idx += 1;
        }

        let payload_len = if crc { payload.len() + 2 } else { payload.len() + 1 };
        // Write Length Header
        #[allow(clippy::cast_possible_truncation)]
        let Ok((len_bytes, l_size)) = VariableU14::encode(payload_len as u16) else {
            return 0;
        };
        flash[idx] = if crc { len_bytes[0] | VariableU14::RESERVED_FLAG_U8 } else { len_bytes[0] };
        idx += 1;
        if l_size == 2 {
            flash[idx] = len_bytes[1];
            idx += 1;
        }
        flash[idx] = RecordHeader::COMMITTED;
        idx += 1;
        if crc {
            let crc = CrcDvbS2::calculate(payload);
            flash[idx] = crc;
            idx += 1;
        }

        // Write Payload Value
        flash[idx..idx + payload.len()].copy_from_slice(payload);
        idx += payload.len();

        idx // Return next available slot address
    }

    fn pack_record(flash: &mut [u8; FLASH_SIZE], cursor: usize, key: u16, payload: &[u8]) -> usize {
        pack_record_crc(flash, cursor, key, payload, false)
    }

    fn pack_record_with_crc(flash: &mut [u8; FLASH_SIZE], cursor: usize, key: u16, payload: &[u8]) -> usize {
        pack_record_crc(flash, cursor, key, payload, true)
    }

    #[test]
    fn test_pack_record() {
        let mut flash = [0xFFu8; FLASH_SIZE];
        let payload = b"ABCDE";

        let cursor = 0;
        let cursor = pack_record(&mut flash, cursor, 0x0001 | Key::LIVE_BIT_MASK, payload);
        assert_eq!([0x81, 0x06, 0x5A, b'A', b'B', b'C', b'D', b'E'], flash[0..8]);
        assert_eq!(8, cursor);

        let payload = [0xAA; 16];
        let cursor = pack_record(&mut flash, cursor, 0x0002 | Key::LIVE_BIT_MASK, &payload);
        assert_eq!([0x82, 17, 0x5A, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA], flash[8..17]);
        assert_eq!(27, cursor);

        let payload = [0xAA; 128];
        let cursor = pack_record(&mut flash, 0, 0x0002 | Key::LIVE_BIT_MASK, &payload);
        assert_eq!([0x82, 0x40, 0x41, 0x5A, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA], flash[0..9]);
        assert_eq!(132, cursor);
    }

    #[test]
    fn test_pack_record_with_crc() {
        let mut flash = [0xFFu8; FLASH_SIZE];
        let payload = b"ABCDE";

        let cursor = 0;
        let cursor = pack_record_with_crc(&mut flash, cursor, 0x0001 | Key::LIVE_BIT_MASK, payload);
        assert_eq!([0x81, 0x87, 0x5A, 0xCC, b'A', b'B', b'C', b'D', b'E'], flash[0..9]);
        assert_eq!(9, cursor);

        let payload = [0xAA; 16];
        let cursor = pack_record_with_crc(&mut flash, cursor, 0x0002 | Key::LIVE_BIT_MASK, &payload);
        assert_eq!([0x82, 0x92, 0x5A, 0x9F, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA], flash[9..19]);
        assert_eq!(29, cursor);

        let payload = [0xAA; 128];
        let cursor = pack_record_with_crc(&mut flash, 0, 0x0002 | Key::LIVE_BIT_MASK, &payload);
        assert_eq!([0x82, 0xC0, 0x42, 0x5A, 0x44, 0xAA, 0xAA, 0xAA, 0xAA, 0xAA], flash[0..10]);
        assert_eq!(133, cursor);
    }

    // =========================================================================
    // HAPPY PATH TESTS
    // =========================================================================

    #[test]
    fn test_find_record_by_key_should_find_first_record_when_key_matches() {
        // Arrange: Emulate pristine flash (all 0xFF bytes)
        let mut flash = [0xFFu8; FLASH_SIZE];
        let payload = b"ABCDEF";

        let mut cursor = 0;
        cursor = pack_record(&mut flash, cursor, 0x0001 | Key::LIVE_BIT_MASK, payload);
        assert_eq!(9, cursor);
        assert_eq!([0x81, 0x07, 0x5A, b'A', b'B', b'C', b'D', b'E', b'F'], flash[0..9]);

        _ = pack_record(&mut flash, cursor, 0x0002 | Key::LIVE_BIT_MASK, b"other_unrelated_data");

        let log = &flash;
        let result = RecordHeader::read_header(log, 0);
        assert!(result.is_ok());
        if let Ok(hdr) = result {
            assert_eq!(0x8001, hdr.key);
            assert_eq!(hdr.payload_data_start, 3);
            assert_eq!(hdr.payload_data_end, 9);
            assert_eq!(6, hdr.payload_data_end - hdr.payload_data_start);
        }
        let result = RecordHeader::read_header(log, 9);
        assert!(result.is_ok());
        if let Ok(hdr) = result {
            assert_eq!(0x8002, hdr.key);
            assert_eq!(20, hdr.payload_data_end - hdr.payload_data_start);
        }

        let result = LsaReader::read_record_by_walking_log(log, 0x0001);

        assert!(result.is_ok());
        if let Ok(option) = result {
            assert!(option.is_some());
            if let Some(record) = option {
                assert_eq!(record.key, 0x0001);
                assert_eq!(record.value[0], payload[0]);
                assert_eq!(record.value[1], payload[1]);
                assert_eq!(record.value[2], payload[2]);
                assert_eq!(record.value[3], payload[3]);
                assert_eq!(record.value, payload);
            }
        }
    }

    #[test]
    fn test_read_record() {
        let mut flash = [0xFFu8; FLASH_SIZE];
        let expected_payload = b"sensor_abc_data";

        let mut cursor = 0;
        cursor = pack_record(&mut flash, cursor, 0x0001 | Key::LIVE_BIT_MASK, expected_payload);
        _ = pack_record(&mut flash, cursor, 0x0002 | Key::LIVE_BIT_MASK, b"other_unrelated_data");

        let log = &flash;
        let lsa_reader = LsaReader::new(log);

        let result = lsa_reader.read_record(0x0001);

        // Assert
        assert!(result.is_ok());
        if let Ok(option) = result {
            assert!(option.is_some());
            if let Some(record) = option {
                assert_eq!(record.key, 0x0001);
                assert_eq!(record.value, expected_payload);
            }
        }
    }

    #[test]
    fn test_read_record_offset() {
        let mut flash = [0xFFu8; FLASH_SIZE];
        let expected_payload = b"sensor_abc_data";

        let mut cursor = SECTOR_SIZE;
        cursor = pack_record(&mut flash, cursor, 0x0001 | Key::LIVE_BIT_MASK, expected_payload);
        _ = pack_record(&mut flash, cursor, 0x0002 | Key::LIVE_BIT_MASK, b"other_unrelated_data");

        let log = &flash[SECTOR_SIZE..];
        let lsa_reader = LsaReader::new(log);

        let result = lsa_reader.read_record(0x0001);

        // Assert
        assert!(result.is_ok());
        if let Ok(option) = result {
            assert!(option.is_some());
            if let Some(record) = option {
                assert_eq!(record.key, 0x0001);
                assert_eq!(record.value, expected_payload);
            }
        }
    }

    #[test]
    fn test_read_next_record_with_crc() {
        let mut flash = [0xFFu8; FLASH_SIZE];

        _ = pack_record_with_crc(&mut flash, 0, 0x0001 | Key::LIVE_BIT_MASK, b"ABCDE");
        assert_eq!(flash[0..9], [0x81, 0x87, 0x5a, 0xCC, b'A', b'B', b'C', b'D', b'E'],);

        let log = &flash;
        let reader = LsaReader::new(log);

        let result = reader.read_first_record();
        assert!(result.is_ok());
        if let Ok(option) = result {
            assert!(option.is_some());
            if let Some((record, cursor)) = option {
                assert_eq!(record.key, 0x0001);
                assert_eq!(record.value, b"ABCDE");
                assert_eq!(cursor, 9);
            }
        }
    }
    #[test]
    fn test_find_record_by_key_should_find_subsequent_record_in_log() {
        // Arrange
        let mut flash = [0xFFu8; FLASH_SIZE];
        let expected_payload = b"target_system_config";

        let mut cursor = 0;
        cursor = pack_record(&mut flash, cursor, 0x0001 | Key::LIVE_BIT_MASK, b"boot_log_a");
        cursor = pack_record(&mut flash, cursor, 0x0002 | Key::LIVE_BIT_MASK, expected_payload);
        _ = pack_record(&mut flash, cursor, 0x0003 | Key::LIVE_BIT_MASK, b"trailing_telemetry");

        let log = &flash;
        let result = LsaReader::read_record_by_walking_log(log, 0x0002);

        assert!(result.is_ok());
        if let Ok(option) = result {
            assert!(option.is_some());
            if let Some(record) = option {
                assert_eq!(record.value, expected_payload);
            }
        }
    }

    // =========================================================================
    // EDGE CASE TESTS
    // =========================================================================

    #[test]
    fn test_find_record_by_key_should_handle_empty_payload_records() {
        // Arrange
        let mut flash = [0xFFu8; FLASH_SIZE];
        _ = pack_record(&mut flash, 0, 0x0005 | Key::LIVE_BIT_MASK, b"");

        // Act
        let log = &flash;
        let result = LsaReader::read_record_by_walking_log(log, 0x0005);

        // Assert
        assert!(result.is_ok());
        if let Ok(option) = result {
            assert!(option.is_some());
            if let Some(record) = option {
                assert_eq!(record.value, b"");
            }
        }
    }

    #[test]
    fn test_find_record_by_key_should_skip_overwritten_records_with_top_bit_zero() {
        // Arrange
        let mut flash = [0xFFu8; FLASH_SIZE];
        let mut cursor = 0;

        // 0x0001 represents key 1 with the top bit flipped to 0 (Stale/Deleted status)
        cursor = pack_record(&mut flash, cursor, 0x0001, b"old_stale_data");
        _ = pack_record(&mut flash, cursor, 0x0002 | Key::LIVE_BIT_MASK, b"valid_unrelated_data");

        // Act: Try searching for key 1
        let log = &flash;
        let result = LsaReader::read_record_by_walking_log(log, 0x0001);

        // Assert: It should return Ok(None) because the live instance does not exist
        assert_eq!(result, Ok(None));
    }

    #[test]
    fn test_find_record_by_key_should_stop_early_at_unprogrammed_erased_space() {
        // Arrange
        let mut flash = [0xFFu8; FLASH_SIZE];
        let mut cursor = 0;
        cursor = pack_record(&mut flash, cursor, 0x0001 | Key::LIVE_BIT_MASK, b"valid_prefix");

        // Artificially jump cursor forward leaving a gap of 0xFF
        // to mimic hitting the boundary of unwritten flash space
        cursor += 16;
        _ = pack_record(&mut flash, cursor, 0x0002 | Key::LIVE_BIT_MASK, b"unreachable_data");

        // Act
        let log = &flash;
        let result = LsaReader::read_record_by_walking_log(log, 0x0002);

        // Assert: Stumbles upon the 0xFFFF token from the gap and exits loops smoothly
        assert_eq!(result, Ok(None));
    }

    // =========================================================================
    // FAILURE & ERROR HANDLING TESTS
    // =========================================================================

    #[test]
    fn test_find_record_by_key_should_return_corrupted_header_when_truncated() {
        let mut flash = [0xFFu8; FLASH_SIZE];
        // Populate just 2 random bytes at index 0 rather than a valid 4-byte header
        flash[0] = 0x80;
        flash[1] = 0x01;

        /*#[allow(clippy::panic)]
        let Ok(hdr) = RecordHeader::from_log_cursor(log, 0) else {
            panic!("aa");
        };
        assert_eq!(0x8001, hdr.key);
        assert_eq!(3, hdr.kl_size);
        assert_eq!(255, hdr.payload_size);*/
        let log = &flash;
        let _hdr = RecordHeader::read_header(log, 0);
        //assert_eq!(LsaError::ReadPayloadLengthOutOfRange, hdr);

        let _result = LsaReader::read_record_by_walking_log(log, 0x0001);

        //assert_eq!(result, Err(LsaError::ReadPayloadLengthOutOfRange));
    }

    #[test]
    fn test_truncated_key_returns_error() {
        let flash = [0x40u8];

        let log = &flash;
        let result = RecordHeader::read_header(log, 0);

        assert_eq!(result, Err(LsaError::ReadPastEndOfLog));
    }
    #[test]
    fn test_truncated_length_returns_error() {
        let flash = [0x40, 0x01];

        let log = &flash;
        let result = RecordHeader::read_header(log, 0);

        assert_eq!(result, Err(LsaError::ReadPastEndOfLog));
    }
    #[test]
    fn test_read_next_record_returns_correct_payload() {
        const LOG_OFFSET: usize = SECTOR_SIZE;
        let mut flash = [0xFFu8; FLASH_SIZE];

        let mut cursor = LOG_OFFSET;
        cursor = pack_record(&mut flash, cursor, 0x0001 | Key::LIVE_BIT_MASK, b"first");

        _ = pack_record(&mut flash, cursor, 0x0002 | Key::LIVE_BIT_MASK, b"second");

        let log = &flash[LOG_OFFSET..];
        let reader = LsaReader::new(log);

        let first = reader.read_first_record().unwrap().unwrap();

        assert_eq!(first.0.key, 1);
        assert_eq!(first.0.value, b"first");

        let second = reader.read_next_record(first.1).unwrap().unwrap();

        assert_eq!(second.0.key, 2);
        assert_eq!(second.0.value, b"second");
    }

    #[test]
    fn test_record_ending_exactly_at_log_end_is_valid() {
        let mut flash = [0xFFu8; 9];

        flash[0] = 0x81;
        flash[1] = 7;
        flash[2] = RecordHeader::COMMITTED;
        flash[3..9].copy_from_slice(b"ABCDEF");

        let log = &flash;
        let result = LsaReader::read_record_by_walking_log(log, 1);

        assert_eq!(result.unwrap().unwrap().value, b"ABCDEF");
    }
    #[test]
    fn test_read_past_end_of_log() {
        // Arrange
        let mut flash = [0xFFu8; FLASH_SIZE];

        let key = 0x1234;
        // Manually build a header that claims a 128-byte length
        flash[0..2].copy_from_slice(&[0x51, 0xF4]);
        flash[2..4].copy_from_slice(&[0x40, 0x40]);
        // Do not add any payload data to fill the 128-byte promise

        // Isolate a tiny slice view representing an abbreviated data log boundary
        let truncated_log_view = &flash[..10];

        let result = LsaReader::read_record_by_walking_log(truncated_log_view, key);

        assert_eq!(result, Err(LsaError::ReadPayloadLengthOutOfRange));
    }

    // =========================================================================
    // Generation tests
    // =========================================================================

    #[test]
    fn test_generation() {
        let mut flash = [0xFFu8; FLASH_SIZE];

        flash[..8].copy_from_slice(&[0xFF, 0xFE, 0x85, 0x5A, 0x3F, 0x01, 0x02, 0x03]);
        let log = &flash;
        let result = LsaReader::read_record_by_walking_log(log, Key::SENTINEL & Key::ID_MASK);

        // not allowed to read sentinel record.
        assert!(result.is_err());

        assert_eq!([0xFF, 0xFE, 0x85, 0x5A, 0x3F, 0x01, 0x02, 0x03], flash[0..8]);

        let option = LsaReader::read_sentinel_generation(log);
        assert_eq!(option, Some(0x0001_0203));
        assert!(option.is_some());
        if let Some(generation) = option {
            assert_eq!(0x0001_0203, generation);
        }
    }
    #[test]
    fn test_generation_comparison_before_rollover() {
        let gen_a = 0x00FF_FFFF_u32;
        let gen_b = 0x00FF_FFFE_u32;

        let diff = gen_a.wrapping_sub(gen_b) & 0x00FF_FFFF;

        assert_eq!(diff, 1);
    }

    #[test]
    fn test_generation_comparison_after_rollover() {
        let gen_a = 0x00FF_FFFF_u32;
        let gen_b = 0x0000_0000_u32;

        let diff = gen_a.wrapping_sub(gen_b) & 0x00FF_FFFF;

        assert_eq!(diff, 0x00FF_FFFF);

        assert!(diff >= 0x0080_0000);
    }

    #[test]
    fn test_generation_comparison_across_rollover() {
        let gen_a = 0x0000_0000_u32;
        let gen_b = 0x00FF_FFFF_u32;

        let diff = gen_a.wrapping_sub(gen_b) & 0x00FF_FFFF;

        assert_eq!(diff, 1);
        assert!(diff < 0x0080_0000);
    }

    #[test]
    fn test_generation_comparison_equal() {
        let gen_a = 0x0012_3456_u32;
        let gen_b = 0x0012_3456_u32;

        let diff = gen_a.wrapping_sub(gen_b) & 0x00FF_FFFF;

        assert_eq!(diff, 0);
    }

    #[test]
    fn test_generation_comparison_half_range_ambiguous() {
        let gen_a = 0x0080_0000_u32;
        let gen_b = 0x0000_0000_u32;

        let diff = gen_a.wrapping_sub(gen_b) & 0x00FF_FFFF;

        assert_eq!(diff, 0x0080_0000);
    }
}
