use super::{LsaError, VariableU14};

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

    /// The number of bytes required to store the key.
    #[inline]
    #[must_use]
    pub fn key_size_unchecked(key: u16) -> usize {
        const MASK: u16 = !VariableU14::RESERVED_FLAG_U16;
        VariableU14::encoded_size_unchecked((key & MASK) as usize)
    }

    #[inline]
    #[must_use]
    pub fn from_log_cursor(log: &[u8], cursor: usize) -> u16 {
        u16::from_be_bytes([log[cursor], log[cursor + 1]])
    }
}

/// Record header.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RecordHeader {
    /// Record key.
    pub key: u16,
    /// Size of record payload.
    pub payload_size: usize,
    /// Size of key field.
    pub k_size: usize,
    /// Size of length field.
    pub l_size: usize,
}

impl RecordHeader {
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
    pub const fn k_size(_k1: u8) -> usize {
        //VariableU14::encoded_size_u8(k1)
        2
    }

    /// Returns the number of bytes required to store the record length.
    #[inline]
    #[must_use]
    pub const fn l_size(l1: u8) -> usize {
        VariableU14::encoded_size_u8(l1)
    }

    /// Returns the record header at the cursor position.
    ///
    /// # Errors
    /// Returns error if the log is shorter than the header.
    #[inline]
    pub fn from_log_cursor(log: &[u8], cursor: usize) -> Result<Self, LsaError> {
        // we need at least 2 bytes, one for the key and one for the length
        // we have this check because we will eventually change to variable length keys.
        let check_end = cursor.checked_add(2).ok_or(LsaError::OffsetOverflow)?;
        if check_end > log.len() {
            return Err(LsaError::ReadPastEndOfLog);
        }

        if log[cursor] == Key::ERASED_FLASH_BYTE && log[cursor + 1] == Key::ERASED_FLASH_BYTE {
            return Ok(Self { key: Key::ERASED_FLASH_WORD, payload_size: 0, k_size: 2, l_size: 1 });
        }
        let (key, k_size) = VariableU14::decode(&log[cursor..cursor + 2]).map_err(|_| LsaError::InvalidRecordKey)?;
        //let key = u16::from_be_bytes([log[cursor], log[cursor + 1]]);
        // Hardcode k_size to 2 for the moment, will eventually be variable length.
        //let k_size = 2;
        // Stop early if we hit unwritten padding at the end of the log
        if !Key::is_valid(key & Key::ID_MASK) {
            return Err(LsaError::InvalidKey);
        }
        // Determine size of length field.
        let key_end = cursor.checked_add(k_size).ok_or(LsaError::OffsetOverflow)?;
        if key_end >= log.len() {
            return Err(LsaError::ReadPastEndOfLog);
        }
        let l_size = Self::l_size(log[cursor + k_size]);

        let header_end = key_end.checked_add(l_size).ok_or(LsaError::OffsetOverflow)?;
        if header_end > log.len() {
            return Err(LsaError::ReadPastEndOfLog);
        }

        // Decode length.
        let (payload_size, decoded_len) =
            VariableU14::decode(&log[key_end..header_end]).map_err(|_| LsaError::ReadPayloadLengthOutOfRange)?;

        if decoded_len != l_size {
            return Err(LsaError::CorruptedHeader);
        }

        Ok(Self { key, payload_size: payload_size as usize, k_size, l_size })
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
