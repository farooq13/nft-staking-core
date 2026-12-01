# NFT Staking Core

This program implements an NFT staking contract built with Anchor, leveraging the Metaplex Core plugins `Attribute` and `FreezeDelegate` plus an Oracle external plugin adapter for time-based transfers. Staking data is managed directly on each asset.

---

## How it works

The program allows users to stake their Core NFTs in a non-custodial way and for a configurable minimum period. When unstaking, rewards are calculated based on how long the NFT was staked and minted to the user's token account.

The staking state is stored directly on each NFT using the **Attribute Plugin**. The NFT is locked using the **FreezeDelegate Plugin**, and the collection's **Attribute Plugin** stores the aggregate `total_staked` count.

---

## Implemented challenge features

### Task 1: Core Plugins

- **Reward claims without unstaking:** `claim_rewards` pays all accrued full-day rewards to the owner's rewards-token account while the NFT remains staked and frozen.
- **Partial-day accrual:** Claims advance `last_claimed_at` by complete reward days, preserving the unused partial day for the next claim or unstake.
- **Burn-to-earn:** `burn_staked_nft` verifies ownership and staked state, adds the outstanding accrued rewards to a one-time 365-day bonus, mints the total to the owner, and burns the NFT with the collection `BurnDelegate`.
- **Collection staking statistics:** The collection Attribute Plugin maintains a decimal-string `total_staked` value. It starts at `"0"`, increments on stake, and decrements on unstake or burn.
- **Burn edge-case protection:** Unstaked NFTs and NFTs owned by another user cannot be burned by this instruction.

### Task 2: Oracle external plugin

- **Static Oracle state:** A collection-scoped `["oracle", collection]` PDA stores Metaplex Core's `OracleValidation` state, while a separate `["oracle_vault", collection]` PDA holds crank rewards.
- **Transfer-only validation:** The collection Oracle adapter listens only to the `Transfer` lifecycle and uses `REJECT` capability. Create, burn, and update lifecycle results are set to `Pass`.
- **UTC transfer window:** The transfer result is `Approved` from 09:00:00 through 16:59:59 UTC and `Rejected` at every other time.
- **Permissionless cranking:** `crank_transfer_oracle` can be called by any account and refreshes the Oracle from the on-chain UTC clock.
- **Boundary incentives:** A successful crank within 15 minutes of the 09:00 or 17:00 UTC boundary earns 0.001 SOL once per boundary. The vault may be funded with `fund_crank_vault` and always preserves its rent-exempt reserve.
- **Program-controlled transfer:** `transfer_nft` verifies ownership, unstaked state, and Oracle approval before transferring through Metaplex Core with the Oracle PDA supplied as a remaining account.

---

## Plugins

### FreezeDelegate Plugin

The **FreezeDelegate Plugin** is an **owner-managed plugin** that allows a delegate to freeze and thaw an asset. While frozen, the asset cannot be transferred. Freezing is as simple as toggling a boolean in the plugin data.

When staking, the plugin is added (or updated if it already exists from a previous stake cycle) and the asset is frozen. On unstake, the asset is unfreezed.

### Attribute Plugin

The **Attribute Plugin** is an **authority-managed plugin** that stores key-value pairs directly on the asset, on-chain. This allows programs to read and write traits without touching off-chain metadata.

This program uses three attributes on each NFT:
- `staked` — `"true"` when the NFT is currently staked, `"false"` otherwise
- `staked_at` — the original stake timestamp, used to enforce the minimum staking period (reset to `"0"` on unstake)
- `last_claimed_at` — the reward accrual checkpoint, advanced on claims and reset to `"0"` on unstake

Each collection also stores `total_staked` as a decimal string in its Attributes plugin. It starts at `"0"`, increments on stake, and decrements on unstake or burn.

Staking adds a `BurnDelegate` plugin controlled by the collection update-authority PDA. This lets the program burn the NFT when its owner opts into the burn-to-earn instruction.

### Oracle External Plugin Adapter

Each collection receives an Oracle adapter that checks only the `Transfer` lifecycle and has `REJECT` capability. Its `base_address` is the collection-scoped `oracle` PDA. The account stores Core's `OracleValidation` data after the Anchor discriminator, so the adapter reads the four lifecycle results from the expected offset.

Transfers are approved from 09:00:00 through 16:59:59 UTC and rejected at all other times. `crank_transfer_oracle` is permissionless and refreshes the state from the on-chain clock. A crank within 15 minutes of the 09:00 or 17:00 UTC boundary can claim a 0.001 SOL reward once per boundary. The `crank_vault` PDA must be funded with `fund_crank_vault`; it retains its rent-exempt reserve. An underfunded crank still refreshes the Oracle but logs that the reward was skipped.

`transfer_nft` checks the current on-chain time, requires an approved Oracle result, and passes the Oracle PDA as a remaining account to the Metaplex Core transfer CPI. Crank before transferring after a boundary. Direct transfers submitted straight to Metaplex Core consume the last crank result, so keep that result current by cranking at each time boundary.

---

## Program State

The `Config` account is a PDA scoped to each collection and holds the staking configuration:

```rust
#[account]
pub struct Config {
    pub points_per_stake: u32,  // reward tokens earned per day
    pub freeze_period: u8,      // minimum days before unstaking is allowed
    pub rewards_bump: u8,
    pub config_bump: u8,
}
```

The `Config` account also acts as the mint authority for the rewards token, which is a separate SPL token mint derived as a PDA from the config.

---

## Instructions

### `create_collection`

Creates a new Metaplex Core collection. The update authority is a PDA derived from the collection key, so the program is the sole authority over NFTs in the collection.

### `mint_nft`

Mints a new Core NFT into the collection. The update authority is the collection, ensuring the program can manage plugins.

### `initialize_config`

Sets up the staking configuration for a collection. Initializes the `Config` account and the rewards token mint. Only needs to be called once per collection.

### `stake`

Stakes an NFT from the collection.

- Verifies the user is the owner of the NFT and that the NFT belongs to the collection
- Adds (or updates) the Attribute Plugin with `staked = true` and `staked_at = <current timestamp>`
- Adds the FreezeDelegate Plugin if this is the first time staking; otherwise updates the existing one

### `unstake`

Unstakes the NFT and mints rewards to the user.

- Validates the NFT is currently staked
- Checks that the minimum freeze period has elapsed
- Calculates full reward days since the last claim (or stake) and mints `days * points_per_stake` reward tokens to the user's ATA
- Resets the staking attributes (`staked = false`, `staked_at = 0`)
- Thaws the asset (FreezeDelegate plugin stays on the asset with `false` state)

### `claim_rewards`

Mints all full-day rewards earned since the last stake or claim, without unstaking the NFT. It advances `last_claimed_at` by the claimed whole days (preserving any partial-day remainder), keeps the original `staked_at` for the minimum-stake-period check, and leaves the NFT frozen.

### `burn_staked_nft`

Permanently burns an NFT that is currently staked and mints its outstanding full-day rewards plus a one-time bonus equal to 365 days of the configured reward rate. It also decrements the collection's `total_staked` count.

### `crank_transfer_oracle`

Permissionlessly refreshes the collection Oracle's transfer validation from the on-chain UTC time. It pays the caller the configured boundary reward when called within 15 minutes of an open or close boundary, at most once per boundary if the vault has enough available balance.

### `fund_crank_vault`

Transfers lamports into the collection's crank reward vault. The vault must preserve its rent-exempt minimum when paying a crank reward.

### `transfer_nft`

Transfers an owned, unstaked Core NFT through Metaplex Core. It rejects the operation outside the UTC transfer window and includes the collection Oracle as a remaining CPI account.

---

## Architecture walkthrough

### Account constraints

The `Stake` and `Unstake` contexts both verify:
- The NFT's `owner` matches the signer
- The NFT's `update_authority` is the collection
- The collection's `update_authority` is the program's PDA

### PDA structure

| Account | Seeds |
|---|---|
| Update Authority | `["update_authority", collection]` |
| Config | `["config", collection]` |
| Rewards Mint | `["rewards", config]` |
| Oracle State | `["oracle", collection]` |
| Crank Vault | `["oracle_vault", collection]` |

---

## Dependencies

```toml
anchor-lang = "0.32.1"
anchor-spl = "0.32.1"
mpl-core = { version = "0.11.1", features = ["anchor"] }
```

---

## Testing

The integration suite covers collection creation, Oracle funding and cranking, minting, staking, reward claims, unstaking, burn-to-earn, ownership and state validation, collection counters, and UTC transfer behavior.

Run the local Anchor test suite from the repository root:

```console
anchor test
```

All 15 integration tests pass.

![NFT staking test suite results](./nft-staking-tests.png)
