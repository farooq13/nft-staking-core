use anchor_lang::prelude::*;
use mpl_core::{
    instructions::{
        AddCollectionExternalPluginAdapterV1CpiBuilder, AddCollectionPluginV1CpiBuilder,
        CreateCollectionV2CpiBuilder,
    },
    types::{
        Attribute, Attributes, ExternalCheckResult, ExternalPluginAdapterInitInfo,
        HookableLifecycleEvent, OracleInitInfo, Plugin, PluginAuthority, ValidationResultsOffset,
    },
    ID as MPL_CORE_ID,
};

use crate::state::OracleState;

const TRANSFER_REJECT_CAPABILITY: u32 = 4;

#[derive(Accounts)]
pub struct CreateCollection<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,
    #[account(mut)]
    pub collection: Signer<'info>,
    /// CHECK: PDA Update authority
    #[account(
        seeds = [b"update_authority", collection.key().as_ref()],
        bump
    )]
    pub update_authority: UncheckedAccount<'info>,
    #[account(
        init,
        payer = payer,
        space = OracleState::SPACE,
        seeds = [b"oracle", collection.key().as_ref()],
        bump
    )]
    pub oracle: Account<'info, OracleState>,
    #[account(
        init,
        payer = payer,
        space = 0,
        owner = system_program.key(),
        seeds = [b"oracle_vault", collection.key().as_ref()],
        bump
    )]
    /// CHECK: This PDA is initialized as a zero-data system-owned lamport vault.
    pub crank_vault: UncheckedAccount<'info>,
    pub system_program: Program<'info, System>,
    /// CHECK: This is the ID of the Metaplex Core program
    #[account(address = MPL_CORE_ID)]
    pub mpl_core_program: UncheckedAccount<'info>,
}
impl<'info> CreateCollection<'info> {
    pub fn create_collection(
        &mut self,
        name: String,
        uri: String,
        bumps: &CreateCollectionBumps,
    ) -> Result<()> {
        self.oracle
            .set_inner(OracleState::new(Clock::get()?.unix_timestamp));

        // Signer seeds for the update authority
        let collection_key = self.collection.key();
        let signer_seeds = &[
            b"update_authority",
            collection_key.as_ref(),
            &[bumps.update_authority],
        ];

        // Create the collection with CPI builder
        CreateCollectionV2CpiBuilder::new(&self.mpl_core_program.to_account_info())
            .collection(&self.collection.to_account_info())
            .payer(&self.payer.to_account_info())
            .update_authority(Some(&self.update_authority.to_account_info()))
            .system_program(&self.system_program.to_account_info())
            .name(name)
            .uri(uri)
            .invoke_signed(&[signer_seeds])?;

        AddCollectionPluginV1CpiBuilder::new(&self.mpl_core_program.to_account_info())
            .collection(&self.collection.to_account_info())
            .payer(&self.payer.to_account_info())
            .authority(Some(&self.update_authority.to_account_info()))
            .system_program(&self.system_program.to_account_info())
            .plugin(Plugin::Attributes(Attributes {
                attribute_list: vec![Attribute {
                    key: "total_staked".to_string(),
                    value: "0".to_string(),
                }],
            }))
            .init_authority(PluginAuthority::UpdateAuthority)
            .invoke_signed(&[signer_seeds])?;

        AddCollectionExternalPluginAdapterV1CpiBuilder::new(
            &self.mpl_core_program.to_account_info(),
        )
        .collection(&self.collection.to_account_info())
        .payer(&self.payer.to_account_info())
        .authority(Some(&self.update_authority.to_account_info()))
        .system_program(&self.system_program.to_account_info())
        .init_info(ExternalPluginAdapterInitInfo::Oracle(OracleInitInfo {
            base_address: self.oracle.key(),
            init_plugin_authority: Some(PluginAuthority::UpdateAuthority),
            lifecycle_checks: vec![(
                HookableLifecycleEvent::Transfer,
                ExternalCheckResult {
                    flags: TRANSFER_REJECT_CAPABILITY,
                },
            )],
            base_address_config: None,
            results_offset: Some(ValidationResultsOffset::Anchor),
        }))
        .invoke_signed(&[signer_seeds])?;

        Ok(())
    }
}
