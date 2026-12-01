use anchor_lang::prelude::*;
use anchor_lang::system_program::{self, Transfer};
use mpl_core::{
    accounts::{BaseAssetV1, BaseCollectionV1},
    instructions::TransferV1CpiBuilder,
    types::{ExternalValidationResult, UpdateAuthority},
    ID as MPL_CORE_ID,
};

use crate::{
    errors::StakingError,
    state::{transfer_result_at, unpaid_reward_boundary_at, OracleState, CRANK_REWARD_LAMPORTS},
};

#[derive(Accounts)]
pub struct CrankTransferOracle<'info> {
    #[account(mut)]
    pub cranker: Signer<'info>,
    /// CHECK: The collection key scopes the oracle and vault PDAs.
    pub collection: UncheckedAccount<'info>,
    #[account(
        mut,
        seeds = [b"oracle", collection.key().as_ref()],
        bump
    )]
    pub oracle: Account<'info, OracleState>,
    #[account(
        mut,
        seeds = [b"oracle_vault", collection.key().as_ref()],
        bump
    )]
    pub crank_vault: SystemAccount<'info>,
    pub system_program: Program<'info, System>,
}

impl CrankTransferOracle<'_> {
    pub fn crank_transfer_oracle(&mut self, bumps: &CrankTransferOracleBumps) -> Result<()> {
        let current_timestamp = Clock::get()?.unix_timestamp;
        self.oracle
            .set_transfer_result(transfer_result_at(current_timestamp));

        if let Some(boundary) =
            unpaid_reward_boundary_at(current_timestamp, self.oracle.last_rewarded_boundary)
        {
            let minimum_balance = Rent::get()?.minimum_balance(0);
            let available_balance = self.crank_vault.lamports().saturating_sub(minimum_balance);
            if available_balance >= CRANK_REWARD_LAMPORTS {
                let collection_key = self.collection.key();
                let vault_seeds = &[
                    b"oracle_vault".as_ref(),
                    collection_key.as_ref(),
                    &[bumps.crank_vault],
                ];
                system_program::transfer(
                    CpiContext::new_with_signer(
                        self.system_program.to_account_info(),
                        Transfer {
                            from: self.crank_vault.to_account_info(),
                            to: self.cranker.to_account_info(),
                        },
                        &[vault_seeds],
                    ),
                    CRANK_REWARD_LAMPORTS,
                )?;
                self.oracle.last_rewarded_boundary = boundary;
            } else {
                msg!("Crank reward skipped: vault does not have enough available lamports");
            }
        }

        Ok(())
    }
}

#[derive(Accounts)]
pub struct FundCrankVault<'info> {
    #[account(mut)]
    pub funder: Signer<'info>,
    /// CHECK: The collection key scopes the vault PDA.
    pub collection: UncheckedAccount<'info>,
    #[account(
        mut,
        seeds = [b"oracle_vault", collection.key().as_ref()],
        bump
    )]
    pub crank_vault: SystemAccount<'info>,
    pub system_program: Program<'info, System>,
}

impl FundCrankVault<'_> {
    pub fn fund_crank_vault(&self, lamports: u64) -> Result<()> {
        require!(lamports > 0, StakingError::InvalidAmount);
        system_program::transfer(
            CpiContext::new(
                self.system_program.to_account_info(),
                Transfer {
                    from: self.funder.to_account_info(),
                    to: self.crank_vault.to_account_info(),
                },
            ),
            lamports,
        )
    }
}

#[derive(Accounts)]
pub struct TransferNft<'info> {
    #[account(mut)]
    pub user: Signer<'info>,
    /// CHECK: Destination owner; Metaplex Core validates the account during CPI.
    pub new_owner: UncheckedAccount<'info>,
    /// CHECK: Parsed as a Core asset and validated against user and collection.
    #[account(mut)]
    pub nft: UncheckedAccount<'info>,
    /// CHECK: Parsed as a Core collection and validated against the update-authority PDA.
    #[account(mut)]
    pub collection: UncheckedAccount<'info>,
    /// CHECK: PDA update authority, validated by seeds.
    #[account(
        seeds = [b"update_authority", collection.key().as_ref()],
        bump
    )]
    pub update_authority: UncheckedAccount<'info>,
    #[account(seeds = [b"oracle", collection.key().as_ref()], bump)]
    pub oracle: Account<'info, OracleState>,
    /// CHECK: Address constrained to the Metaplex Core program.
    #[account(address = MPL_CORE_ID)]
    pub mpl_core_program: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
}

impl TransferNft<'_> {
    pub fn transfer_nft(&self) -> Result<()> {
        let base_asset = BaseAssetV1::try_from(&self.nft.to_account_info())?;
        require!(
            base_asset.owner == self.user.key(),
            StakingError::InvalidOwner
        );
        require!(
            base_asset.update_authority == UpdateAuthority::Collection(self.collection.key()),
            StakingError::InvalidAuthority
        );

        let base_collection = BaseCollectionV1::try_from(&self.collection.to_account_info())?;
        require!(
            base_collection.update_authority == self.update_authority.key(),
            StakingError::InvalidAuthority
        );

        require!(
            transfer_result_at(Clock::get()?.unix_timestamp) == ExternalValidationResult::Approved,
            StakingError::TransferWindowClosed
        );
        require!(
            self.oracle.transfer_is_approved(),
            StakingError::OracleNotCranked
        );

        TransferV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
            .asset(&self.nft.to_account_info())
            .collection(Some(&self.collection.to_account_info()))
            .payer(&self.user.to_account_info())
            .authority(Some(&self.user.to_account_info()))
            .new_owner(&self.new_owner.to_account_info())
            .system_program(Some(&self.system_program.to_account_info()))
            .add_remaining_account(&self.oracle.to_account_info(), false, false)
            .invoke()?;

        Ok(())
    }
}
