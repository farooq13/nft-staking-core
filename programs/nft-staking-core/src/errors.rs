use anchor_lang::error_code;

#[error_code]
pub enum StakingError {
    #[msg("NFT owner key mismatch")]
    InvalidOwner,
    #[msg("Invalid update authority")]
    InvalidAuthority,
    #[msg("NFT already staked")]
    AlreadyStaked,
    #[msg("NFT not staked")]
    NotStaked,
    #[msg("Invalid timestamp value")]
    InvalidTimestamp,
    #[msg("NFT freeze period not elapsed")]
    FreezePeriodNotElapsed,
    #[msg("No rewards are currently available")]
    NoRewardsAvailable,
    #[msg("Invalid collection staking statistics")]
    InvalidCollectionStats,
    #[msg("Overflow")]
    Overflow,
    #[msg("NFT transfers are currently closed")]
    TransferWindowClosed,
    #[msg("Funding amount must be greater than zero")]
    InvalidAmount,
    #[msg("Crank the transfer Oracle before transferring")]
    OracleNotCranked,
}
