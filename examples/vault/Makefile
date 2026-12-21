CONTRACT := vault
ifeq ($(ASSET),rwa)
ID_FILE := out/rwa-vault-id.txt
endif
METHODS := deposit mint withdraw redeem balance total_assets total_supply query_asset preview_deposit preview_mint preview_withdraw preview_redeem convert_to_shares convert_to_assets transfer approve transfer_from allowance max_deposit max_mint max_redeem max_withdraw name symbol decimals
include ../contract.mk
