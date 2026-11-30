use anchor_lang::prelude::*;
use anchor_spl::{
    associated_token::AssociatedToken,
    token_interface::{mint_to_checked, Mint, MintToChecked, TokenAccount, TokenInterface},
};
use mpl_core::{
    accounts::{BaseAssetV1, BaseCollectionV1},
    fetch_plugin,
    instructions::UpdatePluginV1CpiBuilder,
    types::{Attribute, Attributes, Plugin, PluginType, UpdateAuthority},
    ID as MPL_CORE_ID,
};

use crate::{errors::StakingError, state::Config};

const SECONDS_PER_DAY: i64 = 86_400;

#[derive(Accounts)]
pub struct ClaimRewards<'info> {
    #[account(mut)]
    pub user: Signer<'info>,
    /// CHECK: PDA update authority, validated by seeds.
    #[account(
        seeds = [b"update_authority", collection.key().as_ref()],
        bump
    )]
    pub update_authority: UncheckedAccount<'info>,
    #[account(
        seeds = [b"config", collection.key().as_ref()],
        bump = config.config_bump
    )]
    pub config: Account<'info, Config>,
    #[account(
        mut,
        seeds = [b"rewards", config.key().as_ref()],
        bump = config.rewards_bump
    )]
    pub rewards_mint: InterfaceAccount<'info, Mint>,
    #[account(
        init_if_needed,
        payer = user,
        associated_token::mint = rewards_mint,
        associated_token::authority = user,
    )]
    pub user_rewards_ata: InterfaceAccount<'info, TokenAccount>,
    /// CHECK: Validated as a Core asset and against the signer.
    #[account(mut)]
    pub nft: UncheckedAccount<'info>,
    /// CHECK: Validated as a Core collection.
    #[account(mut)]
    pub collection: UncheckedAccount<'info>,
    /// CHECK: Address constrained to the Metaplex Core program.
    #[account(address = MPL_CORE_ID)]
    pub mpl_core_program: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
    pub token_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
}

impl ClaimRewards<'_> {
    pub fn claim_rewards(&mut self, bumps: &ClaimRewardsBumps) -> Result<()> {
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

        let (_, fetched_attributes, _) = fetch_plugin::<BaseAssetV1, Attributes>(
            &self.nft.to_account_info(),
            PluginType::Attributes,
        )
        .map_err(|_| error!(StakingError::NotStaked))?;
        let mut staked = false;
        let mut staked_at = None;
        let mut last_claimed_at = None;
        let mut attribute_list = Vec::with_capacity(fetched_attributes.attribute_list.len());
        for attribute in fetched_attributes.attribute_list {
            match attribute.key.as_str() {
                "staked" => {
                    staked = attribute.value == "true";
                    attribute_list.push(attribute);
                }
                "staked_at" => {
                    staked_at = Some(
                        attribute
                            .value
                            .parse::<i64>()
                            .map_err(|_| error!(StakingError::InvalidTimestamp))?,
                    );
                    attribute_list.push(attribute);
                }
                "last_claimed_at" => {
                    last_claimed_at = Some(
                        attribute
                            .value
                            .parse::<i64>()
                            .map_err(|_| error!(StakingError::InvalidTimestamp))?,
                    );
                    attribute_list.push(attribute);
                }
                _ => attribute_list.push(attribute),
            }
        }
        require!(staked, StakingError::NotStaked);

        let staked_at = staked_at.ok_or(StakingError::InvalidTimestamp)?;
        let current_timestamp = Clock::get()?.unix_timestamp;
        require!(
            current_timestamp >= staked_at,
            StakingError::InvalidTimestamp
        );
        let rewards_start_at = last_claimed_at.unwrap_or(staked_at);
        let elapsed_seconds = current_timestamp
            .checked_sub(rewards_start_at)
            .ok_or(StakingError::InvalidTimestamp)?;
        require!(elapsed_seconds >= 0, StakingError::InvalidTimestamp);
        let staked_days = elapsed_seconds / SECONDS_PER_DAY;
        require!(staked_days > 0, StakingError::NoRewardsAvailable);

        let amount = (staked_days as u64)
            .checked_mul(self.config.points_per_stake as u64)
            .ok_or(StakingError::Overflow)?;
        let next_last_claimed_at = rewards_start_at
            .checked_add(
                staked_days
                    .checked_mul(SECONDS_PER_DAY)
                    .ok_or(StakingError::Overflow)?,
            )
            .ok_or(StakingError::Overflow)?;
        let mut has_last_claimed_at = false;
        for attribute in &mut attribute_list {
            if attribute.key == "last_claimed_at" {
                attribute.value = next_last_claimed_at.to_string();
                has_last_claimed_at = true;
            }
        }
        if !has_last_claimed_at {
            attribute_list.push(Attribute {
                key: "last_claimed_at".to_string(),
                value: next_last_claimed_at.to_string(),
            });
        }

        let collection_key = self.collection.key();
        let update_authority_seeds = &[
            b"update_authority".as_ref(),
            collection_key.as_ref(),
            &[bumps.update_authority],
        ];
        UpdatePluginV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
            .asset(&self.nft.to_account_info())
            .collection(Some(&self.collection.to_account_info()))
            .payer(&self.user.to_account_info())
            .authority(Some(&self.update_authority.to_account_info()))
            .system_program(&self.system_program.to_account_info())
            .plugin(Plugin::Attributes(Attributes { attribute_list }))
            .invoke_signed(&[update_authority_seeds])?;

        let config_seeds = &[
            b"config".as_ref(),
            collection_key.as_ref(),
            &[self.config.config_bump],
        ];
        let config_signer_seeds = &[&config_seeds[..]];
        let cpi_accounts = MintToChecked {
            mint: self.rewards_mint.to_account_info(),
            to: self.user_rewards_ata.to_account_info(),
            authority: self.config.to_account_info(),
        };
        let cpi_ctx = CpiContext::new_with_signer(
            self.token_program.to_account_info(),
            cpi_accounts,
            config_signer_seeds,
        );
        mint_to_checked(cpi_ctx, amount, self.rewards_mint.decimals)?;

        Ok(())
    }
}
