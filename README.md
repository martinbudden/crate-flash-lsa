# `flash-lsa` Rust Crate<br>[![Crates.io](https://img.shields.io/crates/v/flash-lsa.svg)](https://crates.io/crates/flash-lsa) [![Documentation](https://docs.rs/flash-lsa/badge.svg)](https://docs.rs/flash-lsa) [![License: Apache 2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://opensource.org/licenses/Apache-2.0) [![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](https://opensource.org/licenses/MIT) ![open source](https://badgen.net/badge/open/source/blue?icon=github)

The `flash-lsa` crate contains a flash Log Structured Array (**LSA**) allows you to store data permanently on flash memory.

It was originally written to store and retrieve configuration data on embedded systems, and is suitable
for any reasonably small datasets that don't change rapidly.
It can be used to save data like API keys, configuration data, network credentials, or any other data that you want to save permanently.

`flash-lsa` is designed to be a simple persistent configuration store, not a general-purpose embedded flash database.

The library stores values as **Key Value** records in a **Log Structured Array**. That means:

1. New records are appended to the end of the log.
2. If a record changes, the changed record is appended to the end of the file and, once that append has completed successfully,
   the old record is marked as deleted.
3. To delete a record, it is marked deleted by clearing the top bit of its key.
   This is possible because flash allows bits to be changed from 1 to 0
   (flash does not allow bits to be changed from 0 to 1, except by doing a block erase).

A Log Structured Array is "flash friendly" (ie does not cause excessive "wear"),
since records can be added, modified, and deleted without erasing blocks of flash.

This crate is `no_std`, `no alloc`, `no unwrap`, `no expect`, and the Minimum Supported Rust Version (MSRV) is `Rust 1.89`.
The crate is also `no_panic` after initialization. That is it may panic during initialization if wrongly configured,
but it does directly panic after initialization.

## Limitations

Records are stored split into  **Key**,  **Length**, and **Value** fields.

Keys and payload lengths are stored using a `VariableU14` encoding: values of `<= 63` are stored in one byte,
values between `64` and `16,447` are stored in two bytes. The maximum allowed value is `16,447 (0x403F)`.

The values `0`, and `16,447` (`0x403F`) are reserved for system use. This gives a total of `16,446` usable values.

So the absolute maximum amount of data that can be stored is `16,446*16,446 = 270,470,916` bytes, although that is an unlikely scenario.

### Performance characteristics

Because the log has to be walked to access a record, access times are **O(N)** where **N** is the total number of
records (including deleted records) stored.

1. Random-access read a record: **O(N)**.
2. Sequential read a record: **O(1)**.
3. Writing a record: **O(N)** scan followed by an append.
4. Deleting a record: **O(N)** scan followed by a clearing a flash bit.
5. Garbage collection: **O(N)** scan and copying of live records.

The fundamental trade-off is that the implementation favours write simplicity over read performance.
This is appropriate for configuration storage, where reads are relatively infrequent and datasets are small.
It is less appropriate as a general-purpose database.

### Flash characteristics

`flash-lsa` requires the the underlying flash ROM supports successive 1-to-0 programming of the same flash memory location,
(ie it implements the use `embedded_storage::nor_flash` traits `ReadNorFlash`, `NorFlash`, and `MultiwriteNorFlash`)
and the flash ROM can be memory-mapped for reading.

Microcontrollers that support this include:

1. Raspberry Pi pico RP2040 and RP2350 (requires the entire 256-byte page containing the byte to be reprogrammed).
2. STM32F4 family (can reprogram a single byte).
3. Some ESP32 microcontrollers (using external SPI-NOR flash).

### How much flash memory should I allocate for `flash-lsa`?

`flash-lsa` will work using just a single sector (where a sector is the minimum erasable size of flash, `4096` bytes on the Raspberry Pi Pico)
when using one bank of flash, or two sectors if using two banks of flash.

However flash memory wears out if continually programmed and erased, and the more memory allocated for `flash-lsa` the less localized this wear is.

So I recommend you allocate all the memory that is not otherwise used to `flash-lsa`. There is no disadvantage to doing this (since the
memory is not otherwise used) and this will mean that the flash fills up less frequently and so wear is reduced. Indeed for some applications
it may be the case the flash never fills up.

So if you have 256KB of flash left over after you have programmed your Pico, then I recommend you allocate all of this 256KB
(that is 256KB / 4KB = 64 sectors) to `flash-lsa`.

## What happens when the flash memory fills up

When the flash memory fills up it typically contains deleted records. These deleted records take up space which can be recovered.

One way to recover this space is to erase the flash, and then rewrite all the records from values held in memory.

An alternative approach is to divide the flash into two banks. When one bank fills up, erase the other bank,
copy the records from the used bank to the other bank, and then swap banks.

## Implementation of `flash-lsa`

The implementation is designed to be "flash friendly", that is minimize the requirement to erase flash before writing new values.

**To do this it uses the fact that a flash bit may be changed from `1` to `0` without needing to erase the flash.**

Initially the flash memory is set to all `0xFF`. On writing a record some of these bits are cleared.

Writing a record involves the following:

1. the implementation checks if a record of with the same key, length, and value exists: if is does then
   there is no need to re-write the record.
2. If there is a record with the same key but different value,
   then the new record will be appended to the end of the file.
   Once the new record is successfully committed the old record will be marked as deleted (by clearing the top bit of the key).
3. If there is no record with the existing key, then the new record will be appended to the end of the file.

Reading a record involves walking the file, skipping over deleted records, until a record with the specified key is found.

A flags are used to control the interpretation of a key:

* If the top bit (bit 15) of the key is set then the key represents a "live" record.
  If the top bit is clear, then it means the record has been deleted.

The keys `0x0000`, `0xFFFE`, and `0xFFFF` are reserved for internal use.

This allows keys in the range `[0x0001, 0x403E]`.

The length of a record is stored in `CVarint14` (Bijective/Shifted Varint)
Bit-7 of byte-1 is used to indicate if a CRC of the payload is stored (represented as `z` below).

1. A length of 0 to 63 is stored in 1 byte (`z0xxxxxx`).
2. A length of 64 to 16,447 is stored in 2 bytes.The first byte is `z1xxxxxx`. The second byte is `yyyyyyyy`.

### Example

Suppose we now want to store a record with key `0x0721` and value `{ 0x1A, 0x2B, 0x3C, 0x4D }`.
The `CVarint14` encoding of `0x0721` is `0x46E1`.
The length of the payload is 5, since it also includes the committed byte.
Because the length is <= 63 the length (`0x05`) will be stored in 1 byte.
If we write to an empty flash, then the first 16 bytes of flash will be:

```cpp
// 0xC6 is MSB of key(0x07) with bit-7 set, 0xE1 is LSB of key , 0x05 is length, 0x5A is committed byte
{ 0xC6, 0xE1, 0x05, 0x5A, 0x1A, 0x2B, 0x3C, 0x4D }
{ 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF } // unused flash
```

Note that the key is stored in big-endian format, and that bit-7 is set to denote undeleted.

Suppose we now want to store a record with the same key and value `{ 0x11, 0x22, 0x33, 0x44 }`.
To do this we must mark the old record as deleted, by clearing its top bit.
After doing this and writing the new record the first 16 bytes of flash will be:

```cpp
// 0x46 is MSB of key(0x46) with bit-7 clear, 0xE1 is LSB of key, 0x05 is length, 0x5A is committed byte
{ 0x46, 0xE1, 0x05, 0x5A, 0x1A, 0x2B, 0x3C, 0x4D }
// 0xC6 is MSB of key(0x46) with bit-7 set,   0xE1 is LSB of key, 0x05 is length, 0x5A is committed byte
{ 0xC6, 0xE1, 0x05, 0x5A, 0x11, 0x22, 0x33, 0x44 }
```

## Further reading

[Read and write data with the Pi Pico onboard flash](https://www.makermatrix.com/blog/read-and-write-data-with-the-pi-pico-onboard-flash/).

[EEPROM Library](https://arduino-pico.readthedocs.io/en/latest/eeprom.html).

[A little fail-safe filesystem designed for microcontrollers](https://github.com/littlefs-project/littlefs).

## Original implementation

I originally implemented this crate as a C++ library:
[Library-VectorQuaternionMatrix](https://github.com/martinbudden/Library-FlashKLV).

## License

Licensed under either of:

* Apache License, Version 2.0, see: [LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>
* MIT license, see: [LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>

at your option.
