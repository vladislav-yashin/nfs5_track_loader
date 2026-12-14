## ADDED Requirements

### Requirement: Optional expanded native track arena

The loader SHALL offer an opt-in 28 MiB native track arena on the verified executable. It SHALL retain the stock arena when disabled and SHALL NOT modify the executable on disk. It SHALL skip the patch and log the reason if the original initializer cannot be verified or the arena already exists.

#### Scenario: Stock executable with the option enabled

- **WHEN** the loader starts on the verified executable before the arena is initialized and the option is enabled
- **THEN** the game requests the 28 MiB arena using the native allocator

#### Scenario: Option disabled or unsafe to apply

- **WHEN** the option is disabled, an initializer signature differs, or the arena already exists
- **THEN** the loader leaves the initializer operand unchanged
