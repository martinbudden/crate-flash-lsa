# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/).

Releases of the form `0.1.n` do not adhere to [Semantic Versioning](https://semver.org/spec/v2.0.0.html),
that is each release may contain incompatible API changes.

Once the API has stabilized this project will adopt semantic versioning, the first release to do so will be `0.2.0`.

## [0.1.2] - 2026-12-xx

### Changed

- change record storage order to length, key, value.
  This avoids the failure mode where the key field is written and the write of the length field fails (rendering the log unwalkable).

## [0.1.1] - 2026-12-21

### Added

- committed byte to LSA record.
- `FlashStorage` trait.
- CRC checking.

### Changed

- generation counter to a 24-bit unsigned integer.

### Fixed

- made fixes to `LsaWriter`.

## [0.1.0] - 2026-12-18

Initial release.
