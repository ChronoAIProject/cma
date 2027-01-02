"""Signed mbedtls3 format records from the Arch 3.6.8-1 package."""

# Source declarations: library/pk_internal.h in upstream mbedtls-3.6.8.
# For the decoded candidate, replay only the four steps inside its exact projection.
PACKAGE = {
    "name": "mbedtls3",
    "version": "3.6.8-1",
    "architecture": "x86_64",
    "artifact_sha256": "bfb22e6d62031e38a0f6ccc8ad11e128edc3601fdbc9513945fcc3b464ee2b14",
    "authority_type": "arch-signature",
    "authority_sha256": "06bda29b7d2f1579bbcba5fcfe476153dab366584042bd722dcb90a69c824ae4",
}

MTREE = "278fb9883700cf067c9043496e9de23405f99d5c8dd5f31b309ca8ddc56e47c6"
ARCHIVE = "b8683c0d8a7308076934b29141d4dc712f8841556655370a15dc6ddb7197974c"

PINS = {
    ("usr/lib/mbedtls3/libmbedcrypto.so.3.6.8", None): {
        "outer_sha256": "f035dd1872b55ce8694a5401cb505f77e76dc124de89b84e572255a96bf3710d",
        "package_member_locator": "0/204",
        "member": None,
        "mtree_sha256": MTREE,
        "matches": (
            ({"offset": 459144, "size": 141,
              "sha256": "978ca973c84a64a7bcc2183e3d578f4ff4bb24c192dc9c219bca8f0ffdbbe342",
              "projection_sha256": "124e49cdaddc8a6c6c53c5bdd3a68d139d1e521a5e1258850c2961b478c16427",
              "candidate_sha256": "124e49cdaddc8a6c6c53c5bdd3a68d139d1e521a5e1258850c2961b478c16427",
              }, ()),
            ({"offset": 438089, "size": 21053,
              "sha256": "bc01892de2e6ee5d97ebf3e653f7e86fc44736a4d6c339e1649f6781d7bf5296",
              "projection_sha256": "1adea54f4381d17e2b348a612e6c0b43b3a103e6560fc9a2fb48a79200ab5335",
              "candidate_sha256": "1adea54f4381d17e2b348a612e6c0b43b3a103e6560fc9a2fb48a79200ab5335",
              }, ()),
            ({"offset": 437980, "size": 107,
              "sha256": "db485566efd83a7b4f5e771d9e78792231836ab3cbac00c66b810e13a9a0c0a4",
              "projection_sha256": "4e36304995c71bb7c3d19422e209f2f4cafd1d9bfb3917184b055841c0fcc9cf",
              "candidate_sha256": "4e36304995c71bb7c3d19422e209f2f4cafd1d9bfb3917184b055841c0fcc9cf",
              }, ()),
            ({"offset": 438089, "size": 21053,
              "sha256": "bc01892de2e6ee5d97ebf3e653f7e86fc44736a4d6c339e1649f6781d7bf5296",
              "projection_sha256": "1adea54f4381d17e2b348a612e6c0b43b3a103e6560fc9a2fb48a79200ab5335",
              "candidate_sha256": "cc885b2abd80753d508db9237fda6cd9937e0ee3d3b97be05463ddd5995e299c",
              }, ((20303, 20351, 'hex'), (20431, 20495, 'hex'), (20647, 20711, 'hex'), (21001, 21004, 'percent'))),
        ),
    },
    ("usr/lib/mbedtls3/libmbedcrypto.a", "50"): {
        "outer_sha256": ARCHIVE,
        "package_member_locator": "0/201",
        "member": {
            "locator": "50", "path": ["pkparse.c.o"],
            "sha256": "ec4a12e7d9f9cdad01903bc6bb75307a1d33c397a6393da15c30f5523f122102",
        },
        "mtree_sha256": MTREE,
        "matches": (
            ({"offset": 8528, "size": 141,
              "sha256": "978ca973c84a64a7bcc2183e3d578f4ff4bb24c192dc9c219bca8f0ffdbbe342",
              "projection_sha256": "124e49cdaddc8a6c6c53c5bdd3a68d139d1e521a5e1258850c2961b478c16427",
              "candidate_sha256": "124e49cdaddc8a6c6c53c5bdd3a68d139d1e521a5e1258850c2961b478c16427",
              }, ()),
            ({"offset": 8402, "size": 108,
              "sha256": "1145f59260592279accf48886c0902d296eddf371aca68686e3a26b47bd7843a",
              "projection_sha256": "592fd943e890fdaa8ea575c3baa20d38ef3215f5408d4054a4828ac9146edd2f",
              "candidate_sha256": "592fd943e890fdaa8ea575c3baa20d38ef3215f5408d4054a4828ac9146edd2f",
              }, ()),
        ),
    },
    ("usr/lib/mbedtls3/libmbedcrypto.a", "51"): {
        "outer_sha256": ARCHIVE,
        "package_member_locator": "0/201",
        "member": {
            "locator": "51", "path": ["pkwrite.c.o"],
            "sha256": "a964c9b90e5872d4e62a1362b43ef1124fa2641d0b36d31847074b4a5bb96629",
        },
        "mtree_sha256": MTREE,
        "matches": (
            ({"offset": 3601, "size": 133,
              "sha256": "0f89822f5cb9bc5fd2993cdcad14ebf98801518e626548fc13ebdd2f257db19a",
              "projection_sha256": "2a10a4c8135c2d7ec9612f2d07d167c87fc350c248ad7e75cac7bdbe31e7566d",
              "candidate_sha256": "2a10a4c8135c2d7ec9612f2d07d167c87fc350c248ad7e75cac7bdbe31e7566d",
              }, ()),
        ),
    },
}
