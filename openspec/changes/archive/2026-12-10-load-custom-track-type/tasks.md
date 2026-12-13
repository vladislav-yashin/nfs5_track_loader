# Tasks

## 1. Loader contract

- [x] 1.1 Parse and document optional schema 1 `track_type`, including the legacy sprint default and invalid values.
- [x] 1.2 Encode the declared type in both catalogue paths and honor it with previously saved records for the package.

## 2. Verification

- [x] 2.1 Verify the manifest and catalogue cases, 32-bit release build, passive smoke, and strict OpenSpec validation.
  - The staging smoke planned a circuit and a sprint side by side. A probe against a copy of the existing profile updated 58 earlier registrations in memory and verified byte-for-byte that the other record data matched the original.
- [x] 2.2 Verify lap selection for a circuit and sprint behavior for a second installed package in Enhanced with an existing profile.
  - The player confirmed that Location Setup offers lap selection for Brands Hatch Indy and disables it for Small Race Track, which also runs as a sprint. The log confirms the type refresh in 58 saved records.
