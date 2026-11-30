use anchor_lang::prelude::*;
use anchor_spl::{
    associated_token::AssociatedToken,
    token_interface::{mint_to_checked, Mint, MintToChecked, TokenAccount, TokenInterface},
};
use mpl_core::{
    accounts::{BaseAssetV1, BaseCollectionV1},
    fetch_plugin,
    instructions::BurnV1CpiBuilder,
    types::{Attributes, BurnDelegate, PluginAuthority, PluginType, UpdateAuthority},
    ID as MPL_CORE_ID,
};

use super::plugin_utils::update_total_staked;
use crate::{errors::StakingError, state::Config};

const SECONDS_PER_DAY: i64 = 86_400;
const BURN_BONUS_DAYS: u64 = 365;

fn parse_burn_staking_attributes(
    attribute_list: Vec<mpl_core::types::Attribute>,
) -> Result<(bool, Option<i64>, Option<i64>)> {
    let mut staked = false;
    let mut staked_at = None;
    let mut last_claimed_at = None;
    for attribute in attribute_list {
        match attribute.key.as_str() {
            "staked" => staked = attribute.value == "true",
            "staked_at" => {
                staked_at = Some(
                    attribute
                        .value
                        .parse::<i64>()
                        .map_err(|_| error!(StakingError::InvalidTimestamp))?,
                )
            }
            "last_claimed_at" => {
                last_claimed_at = Some(
                    attribute
                        .value
                        .parse::<i64>()
                        .map_err(|_| error!(StakingError::InvalidTimestamp))?,
                )
            }
            _ => {}
        }
    }
    Ok((staked, staked_at, last_claimed_at))
}

fn calculate_burn_reward(
    current_timestamp: i64,
    rewards_start_at: i64,
    points_per_stake: u32,
) -> Result<u64> {
    require!(
        current_timestamp >= rewards_start_at,
        StakingError::InvalidTimestamp
    );
    let elapsed_seconds = current_timestamp
        .checked_sub(rewards_start_at)
        .ok_or(StakingError::InvalidTimestamp)?;
    require!(elapsed_seconds >= 0, StakingError::InvalidTimestamp);
    let staked_days = (elapsed_seconds / SECONDS_PER_DAY) as u64;
    let accrued_rewards = staked_days
        .checked_mul(points_per_stake as u64)
        .ok_or(StakingError::Overflow)?;
    let bonus = BURN_BONUS_DAYS
        .checked_mul(points_per_stake as u64)
        .ok_or(StakingError::Overflow)?;
    Ok(accrued_rewards
        .checked_add(bonus)
        .ok_or(StakingError::Overflow)?)
}

#[derive(Accounts)]
pub struct BurnStakedNft<'info> {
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

impl BurnStakedNft<'_> {
    pub fn burn_staked_nft(&mut self, bumps: &BurnStakedNftBumps) -> Result<()> {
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
        let (staked, staked_at, last_claimed_at) =
            parse_burn_staking_attributes(fetched_attributes.attribute_list)?;
        require!(staked, StakingError::NotStaked);

        let (burn_authority, _, _) = fetch_plugin::<BaseAssetV1, BurnDelegate>(
            &self.nft.to_account_info(),
            PluginType::BurnDelegate,
        )
        .map_err(|_| error!(StakingError::InvalidAuthority))?;
        require!(
            burn_authority == PluginAuthority::UpdateAuthority,
            StakingError::InvalidAuthority
        );

        let current_timestamp = Clock::get()?.unix_timestamp;
        let staked_at = staked_at.ok_or(StakingError::InvalidTimestamp)?;
        require!(
            current_timestamp >= staked_at,
            StakingError::InvalidTimestamp
        );
        let rewards_start_at = last_claimed_at.unwrap_or(staked_at);
        let amount = calculate_burn_reward(
            current_timestamp,
            rewards_start_at,
            self.config.points_per_stake,
        )?;

        let collection_key = self.collection.key();
        let update_authority_seeds = &[
            b"update_authority".as_ref(),
            collection_key.as_ref(),
            &[bumps.update_authority],
        ];
        update_total_staked(
            &self.mpl_core_program.to_account_info(),
            &self.collection.to_account_info(),
            &self.user.to_account_info(),
            &self.update_authority.to_account_info(),
            &self.system_program.to_account_info(),
            update_authority_seeds,
            false,
        )?;

        BurnV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
            .asset(&self.nft.to_account_info())
            .collection(Some(&self.collection.to_account_info()))
            .payer(&self.user.to_account_info())
            .authority(Some(&self.update_authority.to_account_info()))
            .system_program(Some(&self.system_program.to_account_info()))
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

#[cfg(test)]
mod tests {
    use super::*;
    use mpl_core::types::Attribute;

    fn attribute(key: &str, value: &str) -> Attribute {
        Attribute {
            key: key.to_string(),
            value: value.to_string(),
        }
    }

    #[test]
    fn parses_staked_state_and_timestamps() {
        let (staked, staked_at, last_claimed_at) = parse_burn_staking_attributes(vec![
            attribute("staked", "true"),
            attribute("staked_at", "100"),
            attribute("last_claimed_at", "50"),
            attribute("custom", "kept"),
        ])
        .unwrap();

        assert!(staked);
        assert_eq!(staked_at, Some(100));
        assert_eq!(last_claimed_at, Some(50));
    }

    #[test]
    fn parses_missing_optional_claim_timestamp() {
        let (staked, staked_at, last_claimed_at) = parse_burn_staking_attributes(vec![
            attribute("staked", "true"),
            attribute("staked_at", "100"),
        ])
        .unwrap();

        assert!(staked);
        assert_eq!(staked_at, Some(100));
        assert_eq!(last_claimed_at, None);
    }

    #[test]
    fn detects_attribute_marked_not_staked() {
        let (staked, _, _) =
            parse_burn_staking_attributes(vec![attribute("staked", "false")]).unwrap();
        assert!(!staked);
    }

    #[test]
    fn rejects_invalid_staked_timestamp() {
        let error = parse_burn_staking_attributes(vec![
            attribute("staked", "true"),
            attribute("staked_at", "not-a-timestamp"),
        ])
        .unwrap_err();

        assert!(error.to_string().contains("Invalid timestamp value"));
    }

    #[test]
    fn rejects_invalid_last_claimed_timestamp() {
        let error = parse_burn_staking_attributes(vec![
            attribute("staked", "true"),
            attribute("last_claimed_at", "not-a-timestamp"),
        ])
        .unwrap_err();

        assert!(error.to_string().contains("Invalid timestamp value"));
    }

    #[test]
    fn burn_reward_always_includes_365_day_bonus() {
        let reward = calculate_burn_reward(100, 100, 10_000_000).unwrap();
        assert_eq!(reward, 365 * 10_000_000);
    }

    #[test]
    fn burn_reward_adds_full_accrued_days() {
        let reward =
            calculate_burn_reward(100 + (2 * SECONDS_PER_DAY) + 1, 100, 10_000_000).unwrap();
        assert_eq!(reward, (2 * 10_000_000) + (365 * 10_000_000));
    }

    #[test]
    fn burn_reward_rejects_future_rewards_start() {
        let error = calculate_burn_reward(100, 101, 10_000_000).unwrap_err();
        assert!(error.to_string().contains("Invalid timestamp value"));
    }

    #[test]
    fn burn_reward_detects_accrued_reward_overflow() {
        let error = calculate_burn_reward(i64::MAX, 0, u32::MAX).unwrap_err();
        assert!(error.to_string().contains("Overflow"));
    }
}
