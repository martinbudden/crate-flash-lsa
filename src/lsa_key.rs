use super::{CrcDvbS2, LsaError, VariableU14};

/// Record key.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Key;

#[allow(missing_docs)]
impl Key {
    pub const ERASED_FLASH_WORD: u16 = 0xFFFF;
    pub const ERASED_FLASH_BYTE: u8 = 0xFF;

    /// Minimum allowed key value (key of 0 is not allowed).
    pub const KEY_MIN: u16 = 0x0001;
    /// Maximum allowed key value, reserve `MAX_2_BYTE_VALUE` for Sentinel Record.
    pub const KEY_MAX: u16 = VariableU14::MAX_2_BYTE_VALUE - 1;

    /// Top bit set means record is live, top bit clear means record is deleted.
    pub const LIVE_BIT_MASK: u16 = 0x8000;
    /// Mask to obtain part of key used for identification.
    pub const ID_MASK: u16 = 0x7FFF;

    /// SENTINEL record is reserved for use by garbage collection, it is never deleted.
    pub const SENTINEL: u16 = 0xFFFE;

    /// Returns `true` if key is in valid range.
    #[inline]
    #[must_use]
    pub fn is_valid(key: u16) -> bool {
        (Self::KEY_MIN..=Self::KEY_MAX).contains(&key)
    }

    /// Returns `true` if the key is marked as deleted.
    #[inline]
    #[must_use]
    pub fn is_deleted(key: u16) -> bool {
        key & Self::LIVE_BIT_MASK == 0
    }

    /// Returns `true` if the key is live (not marked as deleted).
    #[inline]
    #[must_use]
    pub fn is_live(key: u16) -> bool {
        key & Self::LIVE_BIT_MASK != 0
    }
}

/// Record header.
/// Consists of the following:
/// key: 1 or 2 bytes, encoded as `VariableU14`. Bit-7 of the first byte is clear if the record is deleted.
/// length: 1 or 2 bytes, encoded as `VariableU14`. If bit-7 of the first byte is set, then the record has a CRC byte.
///         The length includes committed byte, the CRC byte (if there is one), and the length of the payload data.
/// committed: 1 byte. Set to `0x5A` if the record has been committed, set to `0xFF` otherwise.
/// crc: optional - CRC of the payload data.
/// payload data.
///
/// Note: the term `payload_size` is used to refer to the length of the entire payload including the committed and crc bytes.
/// The term `payload_data_size` is used to refer to the length of the payload data, excluding the committed and crc bytes.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RecordHeader {
    /// Record key.
    pub key: u16,
    /// Start of the payload data, ie after the CRC byte if there was one.
    pub payload_data_start: usize,
    /// End of the payload data.
    pub payload_data_end: usize,
    /// True if the record has been committed and either the record had no CRC, or the CRC is correct .
    pub is_valid: bool,
}

impl RecordHeader {
    /// Committed value for commit byte.
    pub const COMMITTED: u8 = 0x5A;
    /// Uncommitted value for commit byte.
    pub const UNCOMMITTED: u8 = 0xFF;

    /// Returns `true` if the key is marked as deleted.
    #[inline]
    #[must_use]
    pub fn is_deleted(&self) -> bool {
        Key::is_deleted(self.key)
    }

    /// Returns `true` if the key is live (not marked as deleted).
    #[inline]
    #[must_use]
    pub fn key_is_live(&self) -> bool {
        Key::is_live(self.key)
    }

    /// Returns the number of bytes required to store the record key.
    #[inline]
    #[must_use]
    pub const fn k_size(k1: u8) -> usize {
        VariableU14::encoded_size_u8(k1)
    }

    /// The number of bytes required to store the key.
    #[inline]
    #[must_use]
    pub fn key_size_unchecked(key: u16) -> usize {
        VariableU14::encoded_size_unchecked(usize::from(key & VariableU14::UNRESERVED_MASK_U16))
    }

    /// The number of bytes required to store the key.
    /// # Errors
    #[inline]
    pub fn key_size(key: u16) -> Result<usize, LsaError> {
        VariableU14::encoded_size_u16(key & VariableU14::UNRESERVED_MASK_U16).map_err(|()| LsaError::InvalidRecordKey)
    }

    /// # Errors
    #[inline]
    pub fn key_decode(log: &[u8], cursor: usize) -> Result<(u16, usize), LsaError> {
        let end = cursor.checked_add(2).ok_or(LsaError::OffsetOverflow)?;
        let key_bytes = log.get(cursor..end).ok_or(LsaError::ReadPastEndOfLog)?;
        VariableU14::decode(key_bytes).map_err(|_| LsaError::InvalidRecordKey)
    }

    /// # Errors
    #[inline]
    pub fn length_decode(log: &[u8], cursor: usize) -> Result<(u16, usize), LsaError> {
        let end = cursor.checked_add(2).ok_or(LsaError::OffsetOverflow)?;
        let key_bytes = log.get(cursor..end).ok_or(LsaError::ReadPastEndOfLog)?;
        VariableU14::decode(key_bytes).map_err(|_| LsaError::InvalidRecordKey)
    }

    /// # Errors
    /// Returns the number of bytes required to store the record length.
    #[inline]
    #[must_use]
    pub const fn l_size(l1: u8) -> usize {
        VariableU14::encoded_size_u8(l1 & VariableU14::UNRESERVED_MASK_U8)
    }

    /// Returns the number of bytes required to store the crc length (0 if no crc, otherwise 1).
    #[inline]
    #[must_use]
    pub const fn c_size(l1: u16) -> usize {
        if l1 & VariableU14::RESERVED_FLAG_U16 == 0 { 0 } else { 1 }
    }

    /// Returns the record header at the cursor position.
    ///
    /// # Errors
    /// Returns error if the log is shorter than the header.
    #[inline]
    pub fn read_header(log: &[u8], cursor: usize) -> Result<Self, LsaError> {
        // We need at least 2 bytes, one for the key and one for the length
        let check_end = cursor.checked_add(2).ok_or(LsaError::OffsetOverflow)?;
        if check_end > log.len() {
            return Err(LsaError::ReadPastEndOfLog);
        }

        // Stop early if we hit erased flash at the end of the log
        if log[cursor] == Key::ERASED_FLASH_BYTE && log[cursor + 1] == Key::ERASED_FLASH_BYTE {
            return Ok(Self {
                key: Key::ERASED_FLASH_WORD,
                payload_data_start: 0,
                payload_data_end: 0,
                is_valid: false,
            });
        }

        let (key, k_size) = RecordHeader::key_decode(log, cursor)?;
        if !Key::is_valid(key & Key::ID_MASK) {
            return Err(LsaError::InvalidKey);
        }
        let l_offset = cursor.checked_add(k_size).ok_or(LsaError::OffsetOverflow)?;
        if l_offset >= log.len() {
            return Err(LsaError::ReadPastEndOfLog);
        }
        // Determine size of length field.
        let l_size = Self::l_size(log[l_offset]);

        // Offset of the payload, including the COMMIT byte and theCRC byte, if there is one.
        let payload_offset = l_offset.checked_add(l_size).ok_or(LsaError::OffsetOverflow)?;
        if payload_offset >= log.len() {
            return Err(LsaError::ReadPastEndOfLog);
        }

        // Decode payload size. This includes the COMMIT byte and the CRC byte, if there is one.
        let (payload_size, payload_l_size) =
            VariableU14::decode(&log[l_offset..payload_offset]).map_err(|_| LsaError::ReadPayloadLengthOutOfRange)?;
        if payload_l_size != l_size {
            return Err(LsaError::CorruptedHeader);
        }
        let is_committed = log[payload_offset] == RecordHeader::COMMITTED;
        let c_size = Self::c_size(payload_size);
        // Clear the reserved bit.
        let payload_size = payload_size & VariableU14::UNRESERVED_MASK_U16;

        let crc_offset = payload_offset.checked_add(1).ok_or(LsaError::OffsetOverflow)?;
        let payload_data_start = crc_offset.checked_add(c_size).ok_or(LsaError::OffsetOverflow)?;
        // The length of the payload_data, which excludes the CRC byte, if there was one.
        // payload_data excludes COMMIT byte and CRC byte if there is one.
        let payload_data_size =
            usize::from(payload_size).checked_sub(1 + c_size).ok_or(LsaError::ReadPayloadLengthOutOfRange)?;
        let payload_data_end = payload_data_start.checked_add(payload_data_size).ok_or(LsaError::OffsetOverflow)?;
        if payload_data_end > log.len() {
            return Err(LsaError::TruncatedPayload);
        }
        let crc_ok = if c_size == 0 {
            true
        } else {
            let received_crc = log[crc_offset];
            let calculated_crc = CrcDvbS2::calculate(&log[payload_data_start..payload_data_end]);
            received_crc == calculated_crc
        };

        let is_valid = is_committed && crc_ok;
        Ok(Self { key, payload_data_start, payload_data_end, is_valid })
    }
}

#[cfg(test)]
mod test_traits {
    use super::*;

    fn is_full<T: Sized + Send + Sync + Unpin + Copy + Clone + Default + PartialEq>() {}

    #[test]
    fn normal_types() {
        is_full::<Key>();
        is_full::<RecordHeader>();
    }
}
