use anchor_lang::prelude::*;
use mpl_core::{
    accounts::BaseCollectionV1,
    fetch_plugin,
    instructions::UpdateCollectionPluginV1CpiBuilder,
    types::{Attributes, Plugin, PluginAuthority, PluginType},
};

use crate::errors::StakingError;

pub fn update_total_staked<'info>(
    mpl_core_program: &AccountInfo<'info>,
    collection: &AccountInfo<'info>,
    payer: &AccountInfo<'info>,
    update_authority: &AccountInfo<'info>,
    system_program: &AccountInfo<'info>,
    signer_seeds: &[&[u8]],
    increment: bool,
) -> Result<()> {
    let (plugin_authority, fetched_attributes, _) =
        fetch_plugin::<BaseCollectionV1, Attributes>(collection, PluginType::Attributes)
            .map_err(|_| error!(StakingError::InvalidCollectionStats))?;
    require!(
        plugin_authority == PluginAuthority::UpdateAuthority,
        StakingError::InvalidAuthority
    );

    let mut total_staked = None;
    let mut attribute_list = Vec::with_capacity(fetched_attributes.attribute_list.len());
    for attribute in fetched_attributes.attribute_list {
        if attribute.key == "total_staked" {
            require!(total_staked.is_none(), StakingError::InvalidCollectionStats);
            total_staked = Some(
                attribute
                    .value
                    .parse::<u64>()
                    .map_err(|_| error!(StakingError::InvalidCollectionStats))?,
            );
            attribute_list.push(attribute);
        } else {
            attribute_list.push(attribute);
        }
    }

    let total_staked = total_staked.ok_or(StakingError::InvalidCollectionStats)?;
    let updated_total = if increment {
        total_staked.checked_add(1).ok_or(StakingError::Overflow)?
    } else {
        total_staked
            .checked_sub(1)
            .ok_or(StakingError::InvalidCollectionStats)?
    };

    for attribute in &mut attribute_list {
        if attribute.key == "total_staked" {
            attribute.value = updated_total.to_string();
            break;
        }
    }

    UpdateCollectionPluginV1CpiBuilder::new(mpl_core_program)
        .collection(collection)
        .payer(payer)
        .authority(Some(update_authority))
        .system_program(system_program)
        .plugin(Plugin::Attributes(Attributes { attribute_list }))
        .invoke_signed(&[signer_seeds])?;

    Ok(())
}
