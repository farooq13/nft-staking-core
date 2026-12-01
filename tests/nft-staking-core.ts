import * as anchor from "@coral-xyz/anchor";
import { Program } from "@coral-xyz/anchor";
import { NftStakingCore } from "../target/types/nft_staking_core";
import { SystemProgram } from "@solana/web3.js";
import { MPL_CORE_PROGRAM_ID } from "@metaplex-foundation/mpl-core";
import {
  ASSOCIATED_TOKEN_PROGRAM_ID,
  getAssociatedTokenAddressSync,
  TOKEN_PROGRAM_ID,
} from "@solana/spl-token";
import { expect } from "chai";

const MILLISECONDS_PER_DAY = 86400000;
const POINTS_PER_STAKED_NFT_PER_DAY = 10_000_000;
const FREEZE_PERIOD_IN_DAYS = 7;
const TIME_TRAVEL_IN_DAYS = 1;

describe("nft-staking-core", () => {
  // Configure the client to use the local cluster.
  const provider = anchor.AnchorProvider.env();
  anchor.setProvider(provider);

  const program = anchor.workspace.nftStakingCore as Program<NftStakingCore>;

  // Generate a keypair for the collection
  const collectionKeypair = anchor.web3.Keypair.generate();

  // Find the update authority for the collection (PDA)
  const updateAuthority = anchor.web3.PublicKey.findProgramAddressSync(
    [Buffer.from("update_authority"), collectionKeypair.publicKey.toBuffer()],
    program.programId
  )[0];

  // Generate a keypair for the nft asset
  const nftKeypair = anchor.web3.Keypair.generate();

  // Find the config account (PDA)
  const config = anchor.web3.PublicKey.findProgramAddressSync(
    [Buffer.from("config"), collectionKeypair.publicKey.toBuffer()],
    program.programId
  )[0];

  // Find the rewards mint account (PDA)
  const rewardsMint = anchor.web3.PublicKey.findProgramAddressSync(
    [Buffer.from("rewards"), config.toBuffer()],
    program.programId
  )[0];

  const oracle = anchor.web3.PublicKey.findProgramAddressSync(
    [Buffer.from("oracle"), collectionKeypair.publicKey.toBuffer()],
    program.programId
  )[0];

  const crankVault = anchor.web3.PublicKey.findProgramAddressSync(
    [Buffer.from("oracle_vault"), collectionKeypair.publicKey.toBuffer()],
    program.programId
  )[0];

  it("Create a collection", async () => {
    const collectionName = "Test Collection";
    const collectionUri = "https://example.com/collection";
    const tx = await program.methods
      .createCollection(collectionName, collectionUri)
      .accountsPartial({
        payer: provider.wallet.publicKey,
        collection: collectionKeypair.publicKey,
        updateAuthority,
        oracle,
        crankVault,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .signers([collectionKeypair])
      .rpc();
    console.log("\nYour transaction signature", tx);
    console.log("Collection address", collectionKeypair.publicKey.toBase58());
  });

  it("Funds and permissionlessly cranks the transfer oracle", async () => {
    await program.methods
      .fundCrankVault(new anchor.BN(10_000_000))
      .accountsPartial({
        funder: provider.wallet.publicKey,
        collection: collectionKeypair.publicKey,
        crankVault,
        systemProgram: SystemProgram.programId,
      })
      .rpc();

    const cranker = anchor.web3.Keypair.generate();
    const airdropSignature = await provider.connection.requestAirdrop(
      cranker.publicKey,
      anchor.web3.LAMPORTS_PER_SOL
    );
    await provider.connection.confirmTransaction(airdropSignature);

    await program.methods
      .crankTransferOracle()
      .accountsPartial({
        cranker: cranker.publicKey,
        collection: collectionKeypair.publicKey,
        oracle,
        crankVault,
        systemProgram: SystemProgram.programId,
      })
      .signers([cranker])
      .rpc();

    const state = await program.account.oracleState.fetch(oracle);
    expect(state.validationVersion).to.equal(1);
    expect(state.createResult).to.equal(2);
    expect(state.transferResult).to.be.oneOf([0, 1]);
    expect(state.burnResult).to.equal(2);
    expect(state.updateResult).to.equal(2);
  });

  it("Mint an NFT", async () => {
    const nftName = "Test NFT";
    const nftUri = "https://example.com/nft";
    const tx = await program.methods
      .mintNft(nftName, nftUri)
      .accountsPartial({
        user: provider.wallet.publicKey,
        nft: nftKeypair.publicKey,
        collection: collectionKeypair.publicKey,
        updateAuthority,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .signers([nftKeypair])
      .rpc();
    console.log("\nYour transaction signature", tx);
    console.log("NFT address", nftKeypair.publicKey.toBase58());
  });

  it("Initialize stake config", async () => {
    const tx = await program.methods
      .initializeConfig(POINTS_PER_STAKED_NFT_PER_DAY, FREEZE_PERIOD_IN_DAYS)
      .accountsPartial({
        admin: provider.wallet.publicKey,
        collection: collectionKeypair.publicKey,
        updateAuthority,
        config,
        rewardsMint,
        systemProgram: SystemProgram.programId,
        tokenProgram: TOKEN_PROGRAM_ID,
      })
      .rpc();
    console.log("\nYour transaction signature", tx);
    console.log("Config address", config.toBase58());
    console.log("Points per staked NFT per day", POINTS_PER_STAKED_NFT_PER_DAY);
    console.log("Freeze period in days", FREEZE_PERIOD_IN_DAYS);
    console.log("Rewards mint address", rewardsMint.toBase58());
  });

  it("Rejects burning an unstaked NFT", async () => {
    const unstakedNft = anchor.web3.Keypair.generate();
    await program.methods
      .mintNft("Unstaked NFT", "https://example.com/unstaked")
      .accountsPartial({
        user: provider.wallet.publicKey,
        nft: unstakedNft.publicKey,
        collection: collectionKeypair.publicKey,
        updateAuthority,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .signers([unstakedNft])
      .rpc();

    const userRewardsAta = getAssociatedTokenAddressSync(
      rewardsMint,
      provider.wallet.publicKey,
      false,
      TOKEN_PROGRAM_ID,
      ASSOCIATED_TOKEN_PROGRAM_ID
    );

    try {
      await program.methods
        .burnStakedNft()
        .accountsPartial({
          user: provider.wallet.publicKey,
          updateAuthority,
          config,
          rewardsMint,
          userRewardsAta,
          nft: unstakedNft.publicKey,
          collection: collectionKeypair.publicKey,
          mplCoreProgram: MPL_CORE_PROGRAM_ID,
          systemProgram: SystemProgram.programId,
          tokenProgram: TOKEN_PROGRAM_ID,
          associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
        })
        .rpc();
      throw new Error("Burn unexpectedly succeeded");
    } catch (error) {
      expect(String(error)).to.contain("NFT not staked");
    }
  });

  it("Stake an NFT", async () => {
    const tx = await program.methods
      .stake()
      .accountsPartial({
        user: provider.wallet.publicKey,
        updateAuthority,
        config,
        nft: nftKeypair.publicKey,
        collection: collectionKeypair.publicKey,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .rpc();
    console.log("\nYour transaction signature", tx);
  });

  it("Rejects burning an NFT owned by another user", async () => {
    const wrongOwner = anchor.web3.Keypair.generate();
    const airdropSignature = await provider.connection.requestAirdrop(
      wrongOwner.publicKey,
      anchor.web3.LAMPORTS_PER_SOL
    );
    await provider.connection.confirmTransaction(airdropSignature);

    const wrongOwnerRewardsAta = getAssociatedTokenAddressSync(
      rewardsMint,
      wrongOwner.publicKey,
      false,
      TOKEN_PROGRAM_ID,
      ASSOCIATED_TOKEN_PROGRAM_ID
    );

    try {
      await program.methods
        .burnStakedNft()
        .accountsPartial({
          user: wrongOwner.publicKey,
          updateAuthority,
          config,
          rewardsMint,
          userRewardsAta: wrongOwnerRewardsAta,
          nft: nftKeypair.publicKey,
          collection: collectionKeypair.publicKey,
          mplCoreProgram: MPL_CORE_PROGRAM_ID,
          systemProgram: SystemProgram.programId,
          tokenProgram: TOKEN_PROGRAM_ID,
          associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
        })
        .signers([wrongOwner])
        .rpc();
      throw new Error("Burn unexpectedly succeeded");
    } catch (error) {
      expect(String(error)).to.contain("NFT owner key mismatch");
    }
  });

  /**
   * Helper function to advance time with surfnet_timeTravel RPC method
   * @param params - Time travel params (absoluteEpoch, absoluteSlot, or absoluteTimestamp)
   */
  async function advanceTime(params: {
    absoluteEpoch?: number;
    absoluteSlot?: number;
    absoluteTimestamp?: number;
  }): Promise<void> {
    const rpcResponse = await fetch(provider.connection.rpcEndpoint, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({
        jsonrpc: "2.0",
        id: 1,
        method: "surfnet_timeTravel",
        params: [params],
      }),
    });

    const result = (await rpcResponse.json()) as { error?: any; result?: any };
    if (result.error) {
      throw new Error(`Time travel failed: ${JSON.stringify(result.error)}`);
    }

    await new Promise((resolve) => setTimeout(resolve, 1000));
  }

  it("Time travel to the future", async () => {
    // Advance time in milliseconds
    const currentTimestamp = Date.now();
    await advanceTime({
      absoluteTimestamp:
        currentTimestamp + TIME_TRAVEL_IN_DAYS * MILLISECONDS_PER_DAY,
    });
    console.log("\nTime traveled in days", TIME_TRAVEL_IN_DAYS);
  });

  it("Claims rewards without unstaking", async () => {
    const userRewardsAta = getAssociatedTokenAddressSync(
      rewardsMint,
      provider.wallet.publicKey,
      false,
      TOKEN_PROGRAM_ID,
      ASSOCIATED_TOKEN_PROGRAM_ID
    );
    await program.methods
      .claimRewards()
      .accountsPartial({
        user: provider.wallet.publicKey,
        updateAuthority,
        config,
        rewardsMint,
        userRewardsAta,
        nft: nftKeypair.publicKey,
        collection: collectionKeypair.publicKey,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
        systemProgram: SystemProgram.programId,
        tokenProgram: TOKEN_PROGRAM_ID,
        associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
      })
      .rpc();

    expect(
      await provider.connection.getAccountInfo(nftKeypair.publicKey)
    ).to.not.equal(null);
    expect(
      Number(
        (await provider.connection.getTokenAccountBalance(userRewardsAta)).value
          .amount
      )
    ).to.be.greaterThan(0);
  });

  it("Advances time past the next freeze period", async () => {
    await advanceTime({
      absoluteTimestamp:
        Date.now() +
        (TIME_TRAVEL_IN_DAYS + FREEZE_PERIOD_IN_DAYS) * MILLISECONDS_PER_DAY,
    });
  });

  it("Unstakes an NFT after claiming", async () => {
    const userRewardsAta = getAssociatedTokenAddressSync(
      rewardsMint,
      provider.wallet.publicKey,
      false,
      TOKEN_PROGRAM_ID,
      ASSOCIATED_TOKEN_PROGRAM_ID
    );
    await program.methods
      .unstake()
      .accountsPartial({
        user: provider.wallet.publicKey,
        updateAuthority,
        config,
        rewardsMint,
        userRewardsAta,
        nft: nftKeypair.publicKey,
        collection: collectionKeypair.publicKey,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
        systemProgram: SystemProgram.programId,
        tokenProgram: TOKEN_PROGRAM_ID,
        associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
      })
      .rpc();
  });

  it("Burns a staked NFT for the one-time bonus", async () => {
    await program.methods
      .stake()
      .accountsPartial({
        user: provider.wallet.publicKey,
        updateAuthority,
        config,
        nft: nftKeypair.publicKey,
        collection: collectionKeypair.publicKey,
        systemProgram: SystemProgram.programId,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
      })
      .rpc();

    await advanceTime({
      absoluteTimestamp:
        Date.now() +
        (TIME_TRAVEL_IN_DAYS + FREEZE_PERIOD_IN_DAYS + 1) *
          MILLISECONDS_PER_DAY,
    });

    const userRewardsAta = getAssociatedTokenAddressSync(
      rewardsMint,
      provider.wallet.publicKey,
      false,
      TOKEN_PROGRAM_ID,
      ASSOCIATED_TOKEN_PROGRAM_ID
    );
    await program.methods
      .claimRewards()
      .accountsPartial({
        user: provider.wallet.publicKey,
        updateAuthority,
        config,
        rewardsMint,
        userRewardsAta,
        nft: nftKeypair.publicKey,
        collection: collectionKeypair.publicKey,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
        systemProgram: SystemProgram.programId,
        tokenProgram: TOKEN_PROGRAM_ID,
        associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
      })
      .rpc();

    const balanceBeforeBurn = Number(
      (await provider.connection.getTokenAccountBalance(userRewardsAta)).value
        .amount
    );
    await program.methods
      .burnStakedNft()
      .accountsPartial({
        user: provider.wallet.publicKey,
        updateAuthority,
        config,
        rewardsMint,
        userRewardsAta,
        nft: nftKeypair.publicKey,
        collection: collectionKeypair.publicKey,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
        systemProgram: SystemProgram.programId,
        tokenProgram: TOKEN_PROGRAM_ID,
        associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
      })
      .rpc();

    expect(
      await provider.connection.getAccountInfo(nftKeypair.publicKey)
    ).to.equal(null);
    const balanceAfterBurn = Number(
      (await provider.connection.getTokenAccountBalance(userRewardsAta)).value
        .amount
    );
    expect(balanceAfterBurn - balanceBeforeBurn).to.equal(
      365 * POINTS_PER_STAKED_NFT_PER_DAY
    );

    try {
      await program.methods
        .burnStakedNft()
        .accountsPartial({
          user: provider.wallet.publicKey,
          updateAuthority,
          config,
          rewardsMint,
          userRewardsAta,
          nft: nftKeypair.publicKey,
          collection: collectionKeypair.publicKey,
          mplCoreProgram: MPL_CORE_PROGRAM_ID,
          systemProgram: SystemProgram.programId,
          tokenProgram: TOKEN_PROGRAM_ID,
          associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
        })
        .rpc();
      throw new Error("Replay burn unexpectedly succeeded");
    } catch (error) {
      expect(String(error)).to.not.contain(
        "Replay burn unexpectedly succeeded"
      );
    }
    expect(
      Number(
        (await provider.connection.getTokenAccountBalance(userRewardsAta)).value
          .amount
      )
    ).to.equal(balanceAfterBurn);
  });

  it("Transfers only during the approved UTC hours", async () => {
    const openNft = anchor.web3.Keypair.generate();
    const closedNft = anchor.web3.Keypair.generate();
    for (const nft of [openNft, closedNft]) {
      await program.methods
        .mintNft("Transfer test NFT", "https://example.com/transfer-test")
        .accountsPartial({
          user: provider.wallet.publicKey,
          nft: nft.publicKey,
          collection: collectionKeypair.publicKey,
          updateAuthority,
          systemProgram: SystemProgram.programId,
          mplCoreProgram: MPL_CORE_PROGRAM_ID,
        })
        .signers([nft])
        .rpc();
    }

    const latestSlot = await provider.connection.getSlot("confirmed");
    const latestBlockTime = await provider.connection.getBlockTime(latestSlot);
    if (latestBlockTime === null) {
      throw new Error("Unable to read current block time");
    }
    const currentTimestamp = Math.max(
      latestBlockTime,
      Math.floor(Date.now() / 1000)
    );
    const dayStart = Math.floor(currentTimestamp / 86400) * 86400;
    let closeTimestamp = dayStart + 18 * 3600;
    if (closeTimestamp <= currentTimestamp + 60) {
      closeTimestamp += 86400;
    }

    await advanceTime({ absoluteTimestamp: closeTimestamp * 1000 });
    await program.methods
      .crankTransferOracle()
      .accountsPartial({
        cranker: provider.wallet.publicKey,
        collection: collectionKeypair.publicKey,
        oracle,
        crankVault,
        systemProgram: SystemProgram.programId,
      })
      .rpc();

    const openTimestamp = closeTimestamp + 16 * 3600;
    await advanceTime({ absoluteTimestamp: openTimestamp * 1000 });
    try {
      await program.methods
        .transferNft()
        .accountsPartial({
          user: provider.wallet.publicKey,
          newOwner: anchor.web3.Keypair.generate().publicKey,
          nft: openNft.publicKey,
          collection: collectionKeypair.publicKey,
          updateAuthority,
          oracle,
          mplCoreProgram: MPL_CORE_PROGRAM_ID,
          systemProgram: SystemProgram.programId,
        })
        .rpc();
      throw new Error(
        "Transfer unexpectedly succeeded before the Oracle crank"
      );
    } catch (error) {
      expect(String(error)).to.contain(
        "Crank the transfer Oracle before transferring"
      );
    }

    await program.methods
      .crankTransferOracle()
      .accountsPartial({
        cranker: provider.wallet.publicKey,
        collection: collectionKeypair.publicKey,
        oracle,
        crankVault,
        systemProgram: SystemProgram.programId,
      })
      .rpc();

    await program.methods
      .transferNft()
      .accountsPartial({
        user: provider.wallet.publicKey,
        newOwner: anchor.web3.Keypair.generate().publicKey,
        nft: openNft.publicKey,
        collection: collectionKeypair.publicKey,
        updateAuthority,
        oracle,
        mplCoreProgram: MPL_CORE_PROGRAM_ID,
        systemProgram: SystemProgram.programId,
      })
      .rpc();

    await advanceTime({ absoluteTimestamp: (openTimestamp + 8 * 3600) * 1000 });
    await program.methods
      .crankTransferOracle()
      .accountsPartial({
        cranker: provider.wallet.publicKey,
        collection: collectionKeypair.publicKey,
        oracle,
        crankVault,
        systemProgram: SystemProgram.programId,
      })
      .rpc();

    try {
      await program.methods
        .transferNft()
        .accountsPartial({
          user: provider.wallet.publicKey,
          newOwner: anchor.web3.Keypair.generate().publicKey,
          nft: closedNft.publicKey,
          collection: collectionKeypair.publicKey,
          updateAuthority,
          oracle,
          mplCoreProgram: MPL_CORE_PROGRAM_ID,
          systemProgram: SystemProgram.programId,
        })
        .rpc();
      throw new Error("Transfer unexpectedly succeeded outside the UTC window");
    } catch (error) {
      expect(String(error)).to.contain("NFT transfers are currently closed");
    }
  });
});
