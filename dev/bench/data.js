window.BENCHMARK_DATA = {
  "lastUpdate": 1798507795135,
  "repoUrl": "https://github.com/zcash/halo2",
  "entries": {
    "halo2 Benchmark": [
      {
        "commit": {
          "author": {
            "email": "be.danny.willems@gmail.com",
            "name": "Danny Willems",
            "username": "dannywillems"
          },
          "committer": {
            "email": "noreply@github.com",
            "name": "GitHub",
            "username": "web-flow"
          },
          "distinct": true,
          "id": "50715ff9880ba3310048c1432c942cc2bb9b36a1",
          "message": "Merge pull request #983 from upbqdn/upstream/poseidon-lib-bench\n\nDisable libtest benches for the halo2_poseidon library",
          "timestamp": "2026-11-12T16:29:12+01:00",
          "tree_id": "a1b3460cf31a1d2e9cfa21f1d1a8594636345347",
          "url": "https://github.com/zcash/halo2/commit/50715ff9880ba3310048c1432c942cc2bb9b36a1"
        },
        "date": 1794501119035,
        "tool": "cargo",
        "benches": [
          {
            "name": "WIDTH = 3, RATE = 2-prover",
            "value": 63890056,
            "range": "± 2893831",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 3, RATE = 2-verifier",
            "value": 2585980,
            "range": "± 30450",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-prover",
            "value": 119092853,
            "range": "± 3079864",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-verifier",
            "value": 3000995,
            "range": "± 30360",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-prover",
            "value": 159890586,
            "range": "± 5906327",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-verifier",
            "value": 3230533,
            "range": "± 42295",
            "unit": "ns/iter"
          },
          {
            "name": "Poseidon/2-to-1",
            "value": 30026,
            "range": "± 319",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/510",
            "value": 105765,
            "range": "± 746",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/510",
            "value": 114288,
            "range": "± 1160",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/510",
            "value": 192497,
            "range": "± 514",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/510",
            "value": 192582,
            "range": "± 2276",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/520",
            "value": 107871,
            "range": "± 1364",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/520",
            "value": 116215,
            "range": "± 4361",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/520",
            "value": 194695,
            "range": "± 1299",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/520",
            "value": 194731,
            "range": "± 746",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/1086",
            "value": 225699,
            "range": "± 1306",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/1086",
            "value": 234430,
            "range": "± 935",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/1086",
            "value": 312504,
            "range": "± 2742",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/1086",
            "value": 312523,
            "range": "± 2666",
            "unit": "ns/iter"
          },
          {
            "name": "double-and-add",
            "value": 2401220,
            "range": "± 6591",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/14",
            "value": 3728631,
            "range": "± 18129",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/15",
            "value": 6826112,
            "range": "± 70551",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/16",
            "value": 17242563,
            "range": "± 184278",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/17",
            "value": 33835433,
            "range": "± 184588",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/18",
            "value": 66642319,
            "range": "± 236924",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/3",
            "value": 8230,
            "range": "± 1187",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/4",
            "value": 8762,
            "range": "± 1171",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/5",
            "value": 11840,
            "range": "± 199",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/6",
            "value": 15917,
            "range": "± 1368",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/7",
            "value": 24734,
            "range": "± 472",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/8",
            "value": 39048,
            "range": "± 1052",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/9",
            "value": 82467,
            "range": "± 2561",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/10",
            "value": 152622,
            "range": "± 2605",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/11",
            "value": 283423,
            "range": "± 3301",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/12",
            "value": 550486,
            "range": "± 9615",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/13",
            "value": 1115762,
            "range": "± 17905",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/14",
            "value": 2308218,
            "range": "± 40649",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/15",
            "value": 4847813,
            "range": "± 85870",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/16",
            "value": 10285463,
            "range": "± 178967",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/17",
            "value": 21880565,
            "range": "± 496932",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/18",
            "value": 47439879,
            "range": "± 2245330",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Pallas",
            "value": 23800,
            "range": "± 373",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Vesta",
            "value": 23946,
            "range": "± 70",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/8",
            "value": 2542940,
            "range": "± 27651",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/9",
            "value": 3922952,
            "range": "± 269623",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/10",
            "value": 6952173,
            "range": "± 40106",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/11",
            "value": 11534857,
            "range": "± 452982",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/12",
            "value": 21052750,
            "range": "± 879725",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/13",
            "value": 37257861,
            "range": "± 1482058",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/14",
            "value": 71332588,
            "range": "± 1260965",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/15",
            "value": 127240639,
            "range": "± 808717",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/8",
            "value": 114056130,
            "range": "± 2810795",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/9",
            "value": 239149460,
            "range": "± 18625414",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/10",
            "value": 493031359,
            "range": "± 11322768",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/11",
            "value": 1052054951,
            "range": "± 22403954",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/12",
            "value": 2283815022,
            "range": "± 30939613",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/13",
            "value": 4875677563,
            "range": "± 115122273",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/14",
            "value": 10121113051,
            "range": "± 299226676",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/15",
            "value": 21933560476,
            "range": "± 296700080",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/16",
            "value": 45755365936,
            "range": "± 601315396",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/8",
            "value": 67091443,
            "range": "± 380435",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/9",
            "value": 105920429,
            "range": "± 464363",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/10",
            "value": 182442388,
            "range": "± 606844",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/11",
            "value": 318743829,
            "range": "± 979879",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/12",
            "value": 588417171,
            "range": "± 4102399",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/13",
            "value": 1106009080,
            "range": "± 3016483",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/14",
            "value": 2135355932,
            "range": "± 6620704",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/15",
            "value": 4100554525,
            "range": "± 87531364",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/16",
            "value": 7994624643,
            "range": "± 70432114",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/8",
            "value": 3112562,
            "range": "± 44924",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/9",
            "value": 4550738,
            "range": "± 60078",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/10",
            "value": 7601018,
            "range": "± 88265",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/11",
            "value": 12172162,
            "range": "± 149562",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/12",
            "value": 21794841,
            "range": "± 180568",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/13",
            "value": 38241497,
            "range": "± 2762311",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/14",
            "value": 71578971,
            "range": "± 1944289",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/15",
            "value": 128204826,
            "range": "± 1796357",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/16",
            "value": 240059938,
            "range": "± 3020460",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/1",
            "value": 13385546,
            "range": "± 821941",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/2",
            "value": 14578066,
            "range": "± 1403988",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/16",
            "value": 30507689,
            "range": "± 376378",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/64",
            "value": 85339872,
            "range": "± 842390",
            "unit": "ns/iter"
          }
        ]
      },
      {
        "commit": {
          "author": {
            "email": "be.danny.willems@gmail.com",
            "name": "Danny Willems",
            "username": "dannywillems"
          },
          "committer": {
            "email": "noreply@github.com",
            "name": "GitHub",
            "username": "web-flow"
          },
          "distinct": true,
          "id": "7465edf9110aace00b8c24b96270e1b820fd39fb",
          "message": "Merge pull request #984 from upbqdn/upstream/verifier-scalar\n\nReduce verifier scalar work and MSM allocation",
          "timestamp": "2026-11-14T12:38:35+01:00",
          "tree_id": "d4ac533637f6338a1da75ba867ff8d03f825740c",
          "url": "https://github.com/zcash/halo2/commit/7465edf9110aace00b8c24b96270e1b820fd39fb"
        },
        "date": 1794658769640,
        "tool": "cargo",
        "benches": [
          {
            "name": "plonk-verifier-batch/proofs/1",
            "value": 6989680,
            "range": "± 255134",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/8",
            "value": 11521688,
            "range": "± 186099",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/64",
            "value": 48292019,
            "range": "± 702001",
            "unit": "ns/iter"
          }
        ]
      },
      {
        "commit": {
          "author": {
            "email": "jack@zodl.com",
            "name": "Jack Grigg",
            "username": "str4d"
          },
          "committer": {
            "email": "noreply@github.com",
            "name": "GitHub",
            "username": "web-flow"
          },
          "distinct": true,
          "id": "9fdacc869841cc3d7a1bf4e5d01b53b752c1d1bc",
          "message": "Merge pull request #989 from upbqdn/upstream/pasta-msm-hook\n\nDispatch public MSMs through the Pasta curve hook",
          "timestamp": "2026-11-25T02:55:43Z",
          "tree_id": "cd2d8d335a0f9d7c7c94e2ee0a09e169f4540e37",
          "url": "https://github.com/zcash/halo2/commit/9fdacc869841cc3d7a1bf4e5d01b53b752c1d1bc"
        },
        "date": 1795577807800,
        "tool": "cargo",
        "benches": [
          {
            "name": "WIDTH = 3, RATE = 2-prover",
            "value": 59961719,
            "range": "± 2713825",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 3, RATE = 2-verifier",
            "value": 1414828,
            "range": "± 18995",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-prover",
            "value": 108885459,
            "range": "± 2671922",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-verifier",
            "value": 1704409,
            "range": "± 19345",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-prover",
            "value": 138199527,
            "range": "± 1529738",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-verifier",
            "value": 1864511,
            "range": "± 17042",
            "unit": "ns/iter"
          },
          {
            "name": "Poseidon/2-to-1",
            "value": 25566,
            "range": "± 68",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/510",
            "value": 102103,
            "range": "± 921",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/510",
            "value": 103625,
            "range": "± 1947",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/510",
            "value": 182932,
            "range": "± 376",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/510",
            "value": 182968,
            "range": "± 655",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/520",
            "value": 102918,
            "range": "± 894",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/520",
            "value": 104623,
            "range": "± 1152",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/520",
            "value": 185015,
            "range": "± 1014",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/520",
            "value": 185083,
            "range": "± 2034",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/1086",
            "value": 215344,
            "range": "± 1226",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/1086",
            "value": 217208,
            "range": "± 1285",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/1086",
            "value": 297617,
            "range": "± 974",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/1086",
            "value": 297692,
            "range": "± 1647",
            "unit": "ns/iter"
          },
          {
            "name": "double-and-add",
            "value": 2310706,
            "range": "± 8127",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/14",
            "value": 3606330,
            "range": "± 10773",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/15",
            "value": 6504243,
            "range": "± 30813",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/16",
            "value": 15631719,
            "range": "± 118739",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/17",
            "value": 30675665,
            "range": "± 56268",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/18",
            "value": 60517534,
            "range": "± 201762",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/3",
            "value": 6092,
            "range": "± 941",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/4",
            "value": 7938,
            "range": "± 527",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/5",
            "value": 9982,
            "range": "± 500",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/6",
            "value": 14895,
            "range": "± 371",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/7",
            "value": 23505,
            "range": "± 1772",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/8",
            "value": 48512,
            "range": "± 1476",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/9",
            "value": 83397,
            "range": "± 1313",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/10",
            "value": 149775,
            "range": "± 1891",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/11",
            "value": 280778,
            "range": "± 21022",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/12",
            "value": 546763,
            "range": "± 5176",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/13",
            "value": 1114396,
            "range": "± 19570",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/14",
            "value": 2297329,
            "range": "± 32944",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/15",
            "value": 4845601,
            "range": "± 69852",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/16",
            "value": 10391377,
            "range": "± 132735",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/17",
            "value": 22497189,
            "range": "± 363681",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/18",
            "value": 49719748,
            "range": "± 1219973",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Pallas",
            "value": 19447,
            "range": "± 174",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Vesta",
            "value": 19517,
            "range": "± 66",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/1",
            "value": 142401,
            "range": "± 2139",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/1",
            "value": 49615,
            "range": "± 213",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2",
            "value": 189325,
            "range": "± 571",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2",
            "value": 71317,
            "range": "± 128",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/8",
            "value": 1272914,
            "range": "± 10796",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/8",
            "value": 194397,
            "range": "± 4042",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/16",
            "value": 1410296,
            "range": "± 6067",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/16",
            "value": 323725,
            "range": "± 10195",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/32",
            "value": 1302404,
            "range": "± 8627",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/32",
            "value": 570992,
            "range": "± 10796",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/64",
            "value": 1460692,
            "range": "± 9557",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/64",
            "value": 559377,
            "range": "± 5006",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2048",
            "value": 12422330,
            "range": "± 64546",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2048",
            "value": 6586945,
            "range": "± 68257",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/1",
            "value": 141089,
            "range": "± 316",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/1",
            "value": 50544,
            "range": "± 277",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2",
            "value": 183968,
            "range": "± 1601",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2",
            "value": 71358,
            "range": "± 294",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/8",
            "value": 1328531,
            "range": "± 39927",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/8",
            "value": 196841,
            "range": "± 4321",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/16",
            "value": 1416209,
            "range": "± 15008",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/16",
            "value": 310091,
            "range": "± 10166",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/32",
            "value": 1322308,
            "range": "± 18351",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/32",
            "value": 529936,
            "range": "± 24921",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/64",
            "value": 1418423,
            "range": "± 21369",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/64",
            "value": 558119,
            "range": "± 4630",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2048",
            "value": 12412153,
            "range": "± 55396",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2048",
            "value": 6531914,
            "range": "± 44284",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/8",
            "value": 2737781,
            "range": "± 63211",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/9",
            "value": 4242721,
            "range": "± 216034",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/10",
            "value": 7471723,
            "range": "± 75282",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/11",
            "value": 12426058,
            "range": "± 70375",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/12",
            "value": 22631272,
            "range": "± 78514",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/13",
            "value": 40284882,
            "range": "± 588746",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/14",
            "value": 76561505,
            "range": "± 1445952",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/15",
            "value": 137202285,
            "range": "± 491797",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/8",
            "value": 50930050,
            "range": "± 614454",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/9",
            "value": 101965196,
            "range": "± 1373144",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/10",
            "value": 208364123,
            "range": "± 2872033",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/11",
            "value": 432671349,
            "range": "± 6147942",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/12",
            "value": 902295393,
            "range": "± 13063282",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/13",
            "value": 1904709853,
            "range": "± 36660422",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/14",
            "value": 4071017635,
            "range": "± 68582346",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/15",
            "value": 8443794873,
            "range": "± 159416367",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/16",
            "value": 17559529366,
            "range": "± 305688288",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/8",
            "value": 59314881,
            "range": "± 217297",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/9",
            "value": 90415272,
            "range": "± 265564",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/10",
            "value": 151676422,
            "range": "± 790304",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/11",
            "value": 257862622,
            "range": "± 1752683",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/12",
            "value": 465656473,
            "range": "± 6304874",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/13",
            "value": 854317570,
            "range": "± 7794742",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/14",
            "value": 1626509423,
            "range": "± 17632105",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/15",
            "value": 3113159973,
            "range": "± 35066289",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/16",
            "value": 5783529051,
            "range": "± 36520238",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/8",
            "value": 1759379,
            "range": "± 16252",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/9",
            "value": 2599434,
            "range": "± 18432",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/10",
            "value": 4095622,
            "range": "± 26912",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/11",
            "value": 7069127,
            "range": "± 44235",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/12",
            "value": 13583442,
            "range": "± 117311",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/13",
            "value": 22838764,
            "range": "± 181308",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/14",
            "value": 42885917,
            "range": "± 443712",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/15",
            "value": 81959186,
            "range": "± 4820633",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/16",
            "value": 159377838,
            "range": "± 2093216",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/1",
            "value": 7130102,
            "range": "± 61530",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/2",
            "value": 7221514,
            "range": "± 94296",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/16",
            "value": 8676052,
            "range": "± 76998",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/64",
            "value": 13784538,
            "range": "± 109490",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/1",
            "value": 7130390,
            "range": "± 53256",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/8",
            "value": 8150185,
            "range": "± 95094",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/64",
            "value": 16878445,
            "range": "± 700454",
            "unit": "ns/iter"
          }
        ]
      },
      {
        "commit": {
          "author": {
            "email": "jack@zodl.com",
            "name": "Jack Grigg",
            "username": "str4d"
          },
          "committer": {
            "email": "noreply@github.com",
            "name": "GitHub",
            "username": "web-flow"
          },
          "distinct": true,
          "id": "46c051557b36e58053d1b7f28d533dfb1eec3262",
          "message": "Merge pull request #946 from kriss39/fix/mockprover-selector-only-region\n\ndev: don't panic in MockProver::verify when a region only enables a selector",
          "timestamp": "2026-12-09T22:43:24Z",
          "tree_id": "a640de12623ecd654a34f3ed2db5175e2d7fd788",
          "url": "https://github.com/zcash/halo2/commit/46c051557b36e58053d1b7f28d533dfb1eec3262"
        },
        "date": 1796858417007,
        "tool": "cargo",
        "benches": [
          {
            "name": "WIDTH = 3, RATE = 2-prover",
            "value": 46728313,
            "range": "± 1374181",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 3, RATE = 2-verifier",
            "value": 1155363,
            "range": "± 9581",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-prover",
            "value": 83679912,
            "range": "± 1546476",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-verifier",
            "value": 1408564,
            "range": "± 11543",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-prover",
            "value": 106333639,
            "range": "± 930915",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-verifier",
            "value": 1546521,
            "range": "± 9808",
            "unit": "ns/iter"
          },
          {
            "name": "Poseidon/2-to-1",
            "value": 15388,
            "range": "± 595",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/510",
            "value": 88486,
            "range": "± 236",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/510",
            "value": 89600,
            "range": "± 101",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/510",
            "value": 163058,
            "range": "± 211",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/510",
            "value": 162987,
            "range": "± 583",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/520",
            "value": 90286,
            "range": "± 4238",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/520",
            "value": 91316,
            "range": "± 243",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/520",
            "value": 164881,
            "range": "± 605",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/520",
            "value": 164863,
            "range": "± 614",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/1086",
            "value": 189036,
            "range": "± 1154",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/1086",
            "value": 189519,
            "range": "± 3271",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/1086",
            "value": 262739,
            "range": "± 765",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/1086",
            "value": 262603,
            "range": "± 702",
            "unit": "ns/iter"
          },
          {
            "name": "double-and-add",
            "value": 1999263,
            "range": "± 1634",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/14",
            "value": 3113759,
            "range": "± 2802",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/15",
            "value": 5574417,
            "range": "± 6910",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/16",
            "value": 14063473,
            "range": "± 53324",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/17",
            "value": 28007860,
            "range": "± 154755",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/18",
            "value": 55600949,
            "range": "± 79836",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/3",
            "value": 6111,
            "range": "± 391",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/4",
            "value": 7124,
            "range": "± 277",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/5",
            "value": 9628,
            "range": "± 318",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/6",
            "value": 13221,
            "range": "± 74",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/7",
            "value": 20509,
            "range": "± 178",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/8",
            "value": 33160,
            "range": "± 287",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/9",
            "value": 69013,
            "range": "± 2528",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/10",
            "value": 126905,
            "range": "± 2331",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/11",
            "value": 237495,
            "range": "± 10639",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/12",
            "value": 463783,
            "range": "± 4306",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/13",
            "value": 939238,
            "range": "± 7902",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/14",
            "value": 1955118,
            "range": "± 20685",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/15",
            "value": 4092127,
            "range": "± 45777",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/16",
            "value": 8606347,
            "range": "± 115457",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/17",
            "value": 18309903,
            "range": "± 313141",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/18",
            "value": 39224714,
            "range": "± 699070",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Pallas",
            "value": 18363,
            "range": "± 39",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Vesta",
            "value": 18444,
            "range": "± 44",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/1",
            "value": 122266,
            "range": "± 263",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/1",
            "value": 44812,
            "range": "± 52",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2",
            "value": 165239,
            "range": "± 381",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2",
            "value": 63277,
            "range": "± 260",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/8",
            "value": 1039463,
            "range": "± 46152",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/8",
            "value": 164157,
            "range": "± 2242",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/16",
            "value": 1112633,
            "range": "± 22272",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/16",
            "value": 232827,
            "range": "± 2221",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/32",
            "value": 1016020,
            "range": "± 4378",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/32",
            "value": 415378,
            "range": "± 7541",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/64",
            "value": 1094770,
            "range": "± 31259",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/64",
            "value": 436017,
            "range": "± 3605",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2048",
            "value": 9203829,
            "range": "± 58900",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2048",
            "value": 5205003,
            "range": "± 33419",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/1",
            "value": 121257,
            "range": "± 231",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/1",
            "value": 45711,
            "range": "± 67",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2",
            "value": 159613,
            "range": "± 332",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2",
            "value": 64577,
            "range": "± 87",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/8",
            "value": 1035161,
            "range": "± 5634",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/8",
            "value": 172428,
            "range": "± 852",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/16",
            "value": 1110849,
            "range": "± 36732",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/16",
            "value": 233225,
            "range": "± 3722",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/32",
            "value": 1018462,
            "range": "± 4431",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/32",
            "value": 430339,
            "range": "± 11954",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/64",
            "value": 1091938,
            "range": "± 6533",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/64",
            "value": 435033,
            "range": "± 3989",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2048",
            "value": 9193374,
            "range": "± 63051",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2048",
            "value": 5211820,
            "range": "± 29597",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/8",
            "value": 2060116,
            "range": "± 20809",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/9",
            "value": 3152488,
            "range": "± 22684",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/10",
            "value": 5567190,
            "range": "± 195433",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/11",
            "value": 9200319,
            "range": "± 51922",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/12",
            "value": 16819159,
            "range": "± 53023",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/13",
            "value": 29651857,
            "range": "± 235754",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/14",
            "value": 56882919,
            "range": "± 709232",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/15",
            "value": 101107476,
            "range": "± 590014",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/8",
            "value": 40441507,
            "range": "± 550013",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/9",
            "value": 79741173,
            "range": "± 1706320",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/10",
            "value": 164373211,
            "range": "± 1616540",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/11",
            "value": 339649026,
            "range": "± 6772394",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/12",
            "value": 713522343,
            "range": "± 13583516",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/13",
            "value": 1490685812,
            "range": "± 33948528",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/14",
            "value": 3147854698,
            "range": "± 69334590",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/15",
            "value": 6669207521,
            "range": "± 95949236",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/16",
            "value": 13838600568,
            "range": "± 153075054",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/8",
            "value": 46294172,
            "range": "± 223688",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/9",
            "value": 70000478,
            "range": "± 177195",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/10",
            "value": 115609209,
            "range": "± 454536",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/11",
            "value": 194354543,
            "range": "± 1202520",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/12",
            "value": 349485963,
            "range": "± 742869",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/13",
            "value": 642328201,
            "range": "± 3127334",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/14",
            "value": 1222981120,
            "range": "± 20824717",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/15",
            "value": 2294402277,
            "range": "± 6543092",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/16",
            "value": 4436582020,
            "range": "± 13297880",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/8",
            "value": 1412915,
            "range": "± 19101",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/9",
            "value": 2060096,
            "range": "± 17423",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/10",
            "value": 3264745,
            "range": "± 32210",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/11",
            "value": 5666264,
            "range": "± 54015",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/12",
            "value": 10579892,
            "range": "± 127782",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/13",
            "value": 17750532,
            "range": "± 717459",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/14",
            "value": 32193487,
            "range": "± 503859",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/15",
            "value": 60938832,
            "range": "± 735365",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/16",
            "value": 126938506,
            "range": "± 961479",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/1",
            "value": 5673292,
            "range": "± 53453",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/2",
            "value": 5746442,
            "range": "± 56131",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/16",
            "value": 6851924,
            "range": "± 65338",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/64",
            "value": 10866891,
            "range": "± 396623",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/1",
            "value": 5682769,
            "range": "± 54741",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/8",
            "value": 6537576,
            "range": "± 108176",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/64",
            "value": 13618566,
            "range": "± 159850",
            "unit": "ns/iter"
          }
        ]
      },
      {
        "commit": {
          "author": {
            "email": "jack@zodl.com",
            "name": "Jack Grigg",
            "username": "str4d"
          },
          "committer": {
            "email": "noreply@github.com",
            "name": "GitHub",
            "username": "web-flow"
          },
          "distinct": true,
          "id": "258d7283453d46fcf956f35502d5930fc247f7b8",
          "message": "Merge pull request #1023 from zcash/refactor/circuit-assignment-preparation\n\nAPI changes for alternate backends besides univariate polynomial",
          "timestamp": "2026-12-18T00:37:36Z",
          "tree_id": "8d036c37a2563bf2917be60a4d888c682a16e69d",
          "url": "https://github.com/zcash/halo2/commit/258d7283453d46fcf956f35502d5930fc247f7b8"
        },
        "date": 1797556703397,
        "tool": "cargo",
        "benches": [
          {
            "name": "WIDTH = 3, RATE = 2-prover",
            "value": 57076952,
            "range": "± 853696",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 3, RATE = 2-verifier",
            "value": 1399007,
            "range": "± 22445",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-prover",
            "value": 102336904,
            "range": "± 2949051",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-verifier",
            "value": 1696125,
            "range": "± 13997",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-prover",
            "value": 130085958,
            "range": "± 7540474",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-verifier",
            "value": 1869460,
            "range": "± 13823",
            "unit": "ns/iter"
          },
          {
            "name": "Poseidon/2-to-1",
            "value": 18037,
            "range": "± 215",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/510",
            "value": 105502,
            "range": "± 1555",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/510",
            "value": 107753,
            "range": "± 1362",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/510",
            "value": 194241,
            "range": "± 1679",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/510",
            "value": 194342,
            "range": "± 746",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/520",
            "value": 108001,
            "range": "± 2794",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/520",
            "value": 110013,
            "range": "± 991",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/520",
            "value": 196472,
            "range": "± 1448",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/520",
            "value": 196474,
            "range": "± 7985",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/1086",
            "value": 225931,
            "range": "± 1492",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/1086",
            "value": 227756,
            "range": "± 2681",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/1086",
            "value": 314599,
            "range": "± 3332",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/1086",
            "value": 314440,
            "range": "± 23088",
            "unit": "ns/iter"
          },
          {
            "name": "double-and-add",
            "value": 2419544,
            "range": "± 25378",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/14",
            "value": 4311934,
            "range": "± 17882",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/15",
            "value": 7183726,
            "range": "± 26257",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/16",
            "value": 17516379,
            "range": "± 152825",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/17",
            "value": 33208318,
            "range": "± 142463",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/18",
            "value": 65766784,
            "range": "± 462926",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/3",
            "value": 8277,
            "range": "± 990",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/4",
            "value": 8861,
            "range": "± 779",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/5",
            "value": 11785,
            "range": "± 822",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/6",
            "value": 15865,
            "range": "± 205",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/7",
            "value": 24394,
            "range": "± 586",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/8",
            "value": 39512,
            "range": "± 3297",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/9",
            "value": 82280,
            "range": "± 1959",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/10",
            "value": 151993,
            "range": "± 2347",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/11",
            "value": 282196,
            "range": "± 3951",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/12",
            "value": 548136,
            "range": "± 7636",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/13",
            "value": 1124701,
            "range": "± 135917",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/14",
            "value": 2313051,
            "range": "± 33489",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/15",
            "value": 4846280,
            "range": "± 82892",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/16",
            "value": 10326114,
            "range": "± 205787",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/17",
            "value": 21682644,
            "range": "± 1408203",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/18",
            "value": 47257448,
            "range": "± 1360390",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Pallas",
            "value": 21876,
            "range": "± 115",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Vesta",
            "value": 22178,
            "range": "± 92",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/1",
            "value": 144335,
            "range": "± 1164",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/1",
            "value": 54027,
            "range": "± 93",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2",
            "value": 193885,
            "range": "± 1431",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2",
            "value": 75502,
            "range": "± 1022",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/8",
            "value": 1214012,
            "range": "± 10792",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/8",
            "value": 212850,
            "range": "± 2000",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/16",
            "value": 1313297,
            "range": "± 177013",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/16",
            "value": 344376,
            "range": "± 6517",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/32",
            "value": 1212889,
            "range": "± 14625",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/32",
            "value": 598989,
            "range": "± 23801",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/64",
            "value": 1322597,
            "range": "± 16065",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/64",
            "value": 532715,
            "range": "± 53378",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2048",
            "value": 11450915,
            "range": "± 118877",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2048",
            "value": 6142819,
            "range": "± 67815",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/1",
            "value": 146822,
            "range": "± 1283",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/1",
            "value": 52001,
            "range": "± 266",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2",
            "value": 194267,
            "range": "± 1692",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2",
            "value": 74230,
            "range": "± 354",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/8",
            "value": 1214154,
            "range": "± 11066",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/8",
            "value": 176722,
            "range": "± 1299",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/16",
            "value": 1316325,
            "range": "± 17997",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/16",
            "value": 278995,
            "range": "± 3537",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/32",
            "value": 1215755,
            "range": "± 46864",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/32",
            "value": 481177,
            "range": "± 7924",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/64",
            "value": 1320464,
            "range": "± 11093",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/64",
            "value": 527266,
            "range": "± 4904",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2048",
            "value": 11562554,
            "range": "± 160651",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2048",
            "value": 6222253,
            "range": "± 801360",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/8",
            "value": 2559130,
            "range": "± 37685",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/9",
            "value": 3926547,
            "range": "± 24356",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/10",
            "value": 6983402,
            "range": "± 50315",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/11",
            "value": 11548726,
            "range": "± 572854",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/12",
            "value": 21112459,
            "range": "± 722268",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/13",
            "value": 37502142,
            "range": "± 532176",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/14",
            "value": 71698396,
            "range": "± 1048509",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/15",
            "value": 128082019,
            "range": "± 4734663",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/8",
            "value": 48530083,
            "range": "± 4462606",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/9",
            "value": 96000016,
            "range": "± 1750858",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/10",
            "value": 200579700,
            "range": "± 3293384",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/11",
            "value": 408368029,
            "range": "± 5967114",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/12",
            "value": 865123496,
            "range": "± 17029084",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/13",
            "value": 1817403019,
            "range": "± 28995089",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/14",
            "value": 3787797155,
            "range": "± 112044380",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/15",
            "value": 7871595039,
            "range": "± 149530228",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/16",
            "value": 16563914702,
            "range": "± 306760133",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/8",
            "value": 56202671,
            "range": "± 165160",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/9",
            "value": 85384275,
            "range": "± 7910916",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/10",
            "value": 141770650,
            "range": "± 669054",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/11",
            "value": 238400497,
            "range": "± 956974",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/12",
            "value": 429560775,
            "range": "± 1399932",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/13",
            "value": 788175236,
            "range": "± 74791240",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/14",
            "value": 1505941225,
            "range": "± 7870190",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/15",
            "value": 2818630661,
            "range": "± 106427895",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/16",
            "value": 5422681409,
            "range": "± 85597427",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/8",
            "value": 1709733,
            "range": "± 22213",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/9",
            "value": 2489411,
            "range": "± 43032",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/10",
            "value": 3888155,
            "range": "± 62544",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/11",
            "value": 6675006,
            "range": "± 163179",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/12",
            "value": 12733593,
            "range": "± 270434",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/13",
            "value": 21241328,
            "range": "± 384359",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/14",
            "value": 38293691,
            "range": "± 3999671",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/15",
            "value": 72118060,
            "range": "± 1441810",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/16",
            "value": 149977688,
            "range": "± 9429169",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/1",
            "value": 6727856,
            "range": "± 463716",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/2",
            "value": 6789937,
            "range": "± 136462",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/16",
            "value": 8197172,
            "range": "± 109376",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/64",
            "value": 13230437,
            "range": "± 171627",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/1",
            "value": 6715516,
            "range": "± 144994",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/8",
            "value": 7757471,
            "range": "± 165053",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/64",
            "value": 16350723,
            "range": "± 293724",
            "unit": "ns/iter"
          }
        ]
      },
      {
        "commit": {
          "author": {
            "email": "jack@zodl.com",
            "name": "Jack Grigg",
            "username": "str4d"
          },
          "committer": {
            "email": "noreply@github.com",
            "name": "GitHub",
            "username": "web-flow"
          },
          "distinct": true,
          "id": "4683658cbb3c6ff08d937e43f2bb9402394d5558",
          "message": "Merge pull request #1044 from zcash/mockprover-lookup-input-footprint\n\nMockProver: check the cells that the inputs of an enabled lookup read",
          "timestamp": "2026-12-23T00:47:06Z",
          "tree_id": "256203cc73e37974cc7f1db0551c34d3e5858884",
          "url": "https://github.com/zcash/halo2/commit/4683658cbb3c6ff08d937e43f2bb9402394d5558"
        },
        "date": 1797989223694,
        "tool": "cargo",
        "benches": [
          {
            "name": "WIDTH = 3, RATE = 2-prover",
            "value": 59045623,
            "range": "± 1460867",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 3, RATE = 2-verifier",
            "value": 1355333,
            "range": "± 20507",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-prover",
            "value": 108287121,
            "range": "± 1626513",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-verifier",
            "value": 1637551,
            "range": "± 13086",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-prover",
            "value": 136570513,
            "range": "± 1143546",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-verifier",
            "value": 1802960,
            "range": "± 18376",
            "unit": "ns/iter"
          },
          {
            "name": "Poseidon/2-to-1",
            "value": 15036,
            "range": "± 52",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/510",
            "value": 94924,
            "range": "± 353",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/510",
            "value": 97392,
            "range": "± 525",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/510",
            "value": 173876,
            "range": "± 2599",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/510",
            "value": 173916,
            "range": "± 1000",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/520",
            "value": 97350,
            "range": "± 396",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/520",
            "value": 99486,
            "range": "± 1937",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/520",
            "value": 176332,
            "range": "± 1915",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/520",
            "value": 175854,
            "range": "± 1420",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/1086",
            "value": 202501,
            "range": "± 1046",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/1086",
            "value": 205350,
            "range": "± 2050",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/1086",
            "value": 281886,
            "range": "± 10048",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/1086",
            "value": 281974,
            "range": "± 1273",
            "unit": "ns/iter"
          },
          {
            "name": "double-and-add",
            "value": 2096399,
            "range": "± 42453",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/14",
            "value": 4611797,
            "range": "± 10033",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/15",
            "value": 7102902,
            "range": "± 51920",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/16",
            "value": 15184485,
            "range": "± 273681",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/17",
            "value": 29399638,
            "range": "± 418115",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/18",
            "value": 56127044,
            "range": "± 550318",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/3",
            "value": 8706,
            "range": "± 1087",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/4",
            "value": 8509,
            "range": "± 196",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/5",
            "value": 10791,
            "range": "± 478",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/6",
            "value": 15373,
            "range": "± 140",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/7",
            "value": 23960,
            "range": "± 456",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/8",
            "value": 48124,
            "range": "± 959",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/9",
            "value": 79983,
            "range": "± 1501",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/10",
            "value": 141466,
            "range": "± 2092",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/11",
            "value": 260689,
            "range": "± 3176",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/12",
            "value": 496731,
            "range": "± 41384",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/13",
            "value": 993823,
            "range": "± 16377",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/14",
            "value": 2031011,
            "range": "± 19266",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/15",
            "value": 4219879,
            "range": "± 44802",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/16",
            "value": 9138033,
            "range": "± 115556",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/17",
            "value": 19706982,
            "range": "± 744859",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/18",
            "value": 43163689,
            "range": "± 841084",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Pallas",
            "value": 19432,
            "range": "± 93",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Vesta",
            "value": 19514,
            "range": "± 98",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/1",
            "value": 130935,
            "range": "± 1497",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/1",
            "value": 46852,
            "range": "± 99",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2",
            "value": 181846,
            "range": "± 344",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2",
            "value": 65830,
            "range": "± 144",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/8",
            "value": 1259234,
            "range": "± 8478",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/8",
            "value": 176569,
            "range": "± 3113",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/16",
            "value": 1360262,
            "range": "± 7840",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/16",
            "value": 290712,
            "range": "± 5362",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/32",
            "value": 1262864,
            "range": "± 13351",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/32",
            "value": 491206,
            "range": "± 18896",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/64",
            "value": 1376695,
            "range": "± 8086",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/64",
            "value": 537234,
            "range": "± 4081",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2048",
            "value": 11595047,
            "range": "± 107476",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2048",
            "value": 5862992,
            "range": "± 36909",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/1",
            "value": 133802,
            "range": "± 487",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/1",
            "value": 47667,
            "range": "± 122",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2",
            "value": 176873,
            "range": "± 822",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2",
            "value": 66354,
            "range": "± 1105",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/8",
            "value": 1263528,
            "range": "± 5616",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/8",
            "value": 175311,
            "range": "± 2904",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/16",
            "value": 1371469,
            "range": "± 17731",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/16",
            "value": 288941,
            "range": "± 9187",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/32",
            "value": 1274061,
            "range": "± 13238",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/32",
            "value": 513948,
            "range": "± 12117",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/64",
            "value": 1387960,
            "range": "± 6814",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/64",
            "value": 537322,
            "range": "± 4669",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2048",
            "value": 11682100,
            "range": "± 101912",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2048",
            "value": 5891139,
            "range": "± 39780",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/8",
            "value": 2627707,
            "range": "± 73233",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/9",
            "value": 4024771,
            "range": "± 31798",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/10",
            "value": 6992884,
            "range": "± 32313",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/11",
            "value": 11577741,
            "range": "± 67979",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/12",
            "value": 21129760,
            "range": "± 94534",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/13",
            "value": 37131690,
            "range": "± 596350",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/14",
            "value": 70945711,
            "range": "± 1245513",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/15",
            "value": 126850131,
            "range": "± 640429",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/8",
            "value": 47706329,
            "range": "± 668680",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/9",
            "value": 93767353,
            "range": "± 2178137",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/10",
            "value": 193056561,
            "range": "± 2703065",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/11",
            "value": 398471361,
            "range": "± 5654314",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/12",
            "value": 856228598,
            "range": "± 13464662",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/13",
            "value": 1764790324,
            "range": "± 33345764",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/14",
            "value": 3713233603,
            "range": "± 42334530",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/15",
            "value": 7841944977,
            "range": "± 124645327",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/16",
            "value": 16285485790,
            "range": "± 222039246",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/8",
            "value": 56010787,
            "range": "± 256241",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/9",
            "value": 85093807,
            "range": "± 131702",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/10",
            "value": 141552925,
            "range": "± 270486",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/11",
            "value": 238133256,
            "range": "± 329517",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/12",
            "value": 430269410,
            "range": "± 1073983",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/13",
            "value": 780726027,
            "range": "± 3818820",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/14",
            "value": 1494714752,
            "range": "± 9537737",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/15",
            "value": 2804653589,
            "range": "± 6703124",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/16",
            "value": 5374521734,
            "range": "± 19997436",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/8",
            "value": 1659584,
            "range": "± 20425",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/9",
            "value": 2440377,
            "range": "± 24632",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/10",
            "value": 3744829,
            "range": "± 30106",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/11",
            "value": 6350571,
            "range": "± 60308",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/12",
            "value": 12254943,
            "range": "± 394886",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/13",
            "value": 20251027,
            "range": "± 224803",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/14",
            "value": 36727652,
            "range": "± 497406",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/15",
            "value": 69894059,
            "range": "± 890063",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/16",
            "value": 145036656,
            "range": "± 1645807",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/1",
            "value": 6410085,
            "range": "± 383233",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/2",
            "value": 6484494,
            "range": "± 56692",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/16",
            "value": 7887416,
            "range": "± 82677",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/64",
            "value": 12753770,
            "range": "± 140702",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/1",
            "value": 6411276,
            "range": "± 51923",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/8",
            "value": 7319381,
            "range": "± 93876",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/64",
            "value": 15234273,
            "range": "± 153528",
            "unit": "ns/iter"
          }
        ]
      },
      {
        "commit": {
          "author": {
            "email": "jack@zodl.com",
            "name": "Jack Grigg",
            "username": "str4d"
          },
          "committer": {
            "email": "noreply@github.com",
            "name": "GitHub",
            "username": "web-flow"
          },
          "distinct": true,
          "id": "c37a62391559cbc746b84460570c99a6ad6ddcaa",
          "message": "Merge pull request #1046 from zcash/mockprover-harden-circuit-layouts\n\ndev: `MockProver` changes to harden circuit layouts",
          "timestamp": "2026-12-23T01:05:46Z",
          "tree_id": "cfb4cbaeb5399717c50fbe19ae51194ca90f15c3",
          "url": "https://github.com/zcash/halo2/commit/c37a62391559cbc746b84460570c99a6ad6ddcaa"
        },
        "date": 1797990167708,
        "tool": "cargo",
        "benches": [
          {
            "name": "WIDTH = 3, RATE = 2-prover",
            "value": 46943358,
            "range": "± 315960",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 3, RATE = 2-verifier",
            "value": 1155548,
            "range": "± 9906",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-prover",
            "value": 85255629,
            "range": "± 2165198",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-verifier",
            "value": 1409018,
            "range": "± 9897",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-prover",
            "value": 108868369,
            "range": "± 1364807",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-verifier",
            "value": 1549338,
            "range": "± 8891",
            "unit": "ns/iter"
          },
          {
            "name": "Poseidon/2-to-1",
            "value": 15384,
            "range": "± 94",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/510",
            "value": 87847,
            "range": "± 336",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/510",
            "value": 89714,
            "range": "± 332",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/510",
            "value": 162115,
            "range": "± 1179",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/510",
            "value": 162102,
            "range": "± 187",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/520",
            "value": 89666,
            "range": "± 2216",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/520",
            "value": 91547,
            "range": "± 320",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/520",
            "value": 163922,
            "range": "± 437",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/520",
            "value": 163895,
            "range": "± 428",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/1086",
            "value": 187672,
            "range": "± 549",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/1086",
            "value": 189460,
            "range": "± 1466",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/1086",
            "value": 261928,
            "range": "± 690",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/1086",
            "value": 261848,
            "range": "± 1501",
            "unit": "ns/iter"
          },
          {
            "name": "double-and-add",
            "value": 1939092,
            "range": "± 6165",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/14",
            "value": 6301103,
            "range": "± 12204",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/15",
            "value": 11578598,
            "range": "± 47958",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/16",
            "value": 21525814,
            "range": "± 51292",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/17",
            "value": 43748345,
            "range": "± 195183",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/18",
            "value": 89903972,
            "range": "± 467847",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/3",
            "value": 6131,
            "range": "± 525",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/4",
            "value": 7151,
            "range": "± 449",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/5",
            "value": 9564,
            "range": "± 273",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/6",
            "value": 13194,
            "range": "± 179",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/7",
            "value": 20516,
            "range": "± 199",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/8",
            "value": 33235,
            "range": "± 536",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/9",
            "value": 69697,
            "range": "± 2507",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/10",
            "value": 126868,
            "range": "± 6156",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/11",
            "value": 237985,
            "range": "± 2906",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/12",
            "value": 463373,
            "range": "± 4838",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/13",
            "value": 937683,
            "range": "± 9044",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/14",
            "value": 1952877,
            "range": "± 18730",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/15",
            "value": 4099067,
            "range": "± 44326",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/16",
            "value": 8598026,
            "range": "± 107174",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/17",
            "value": 18152312,
            "range": "± 254154",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/18",
            "value": 38444435,
            "range": "± 625952",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Pallas",
            "value": 18427,
            "range": "± 49",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Vesta",
            "value": 18473,
            "range": "± 84",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/1",
            "value": 122849,
            "range": "± 151",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/1",
            "value": 45587,
            "range": "± 129",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2",
            "value": 164220,
            "range": "± 356",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2",
            "value": 64135,
            "range": "± 456",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/8",
            "value": 1036476,
            "range": "± 14056",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/8",
            "value": 173396,
            "range": "± 829",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/16",
            "value": 1112275,
            "range": "± 5766",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/16",
            "value": 230917,
            "range": "± 4375",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/32",
            "value": 1018394,
            "range": "± 6700",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/32",
            "value": 491769,
            "range": "± 12572",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/64",
            "value": 1094951,
            "range": "± 12682",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/64",
            "value": 433776,
            "range": "± 4677",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2048",
            "value": 9197753,
            "range": "± 32181",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2048",
            "value": 5210620,
            "range": "± 33520",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/1",
            "value": 119823,
            "range": "± 175",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/1",
            "value": 45440,
            "range": "± 36",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2",
            "value": 162777,
            "range": "± 273",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2",
            "value": 64054,
            "range": "± 110",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/8",
            "value": 1038166,
            "range": "± 7977",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/8",
            "value": 146244,
            "range": "± 4198",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/16",
            "value": 1112588,
            "range": "± 48823",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/16",
            "value": 268341,
            "range": "± 4833",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/32",
            "value": 1017837,
            "range": "± 12059",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/32",
            "value": 404869,
            "range": "± 5024",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/64",
            "value": 1096341,
            "range": "± 10534",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/64",
            "value": 436825,
            "range": "± 22627",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2048",
            "value": 9202776,
            "range": "± 55282",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2048",
            "value": 5209157,
            "range": "± 39942",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/8",
            "value": 2062265,
            "range": "± 15572",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/9",
            "value": 3156976,
            "range": "± 31296",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/10",
            "value": 5565971,
            "range": "± 36194",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/11",
            "value": 9197665,
            "range": "± 37242",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/12",
            "value": 16814202,
            "range": "± 94097",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/13",
            "value": 29773267,
            "range": "± 289913",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/14",
            "value": 57148771,
            "range": "± 760538",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/15",
            "value": 101245213,
            "range": "± 521385",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/8",
            "value": 40256454,
            "range": "± 339385",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/9",
            "value": 80027701,
            "range": "± 944182",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/10",
            "value": 164350398,
            "range": "± 2702076",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/11",
            "value": 338286737,
            "range": "± 5884534",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/12",
            "value": 712088977,
            "range": "± 15964459",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/13",
            "value": 1508298550,
            "range": "± 28817773",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/14",
            "value": 3165849383,
            "range": "± 47642609",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/15",
            "value": 6588505965,
            "range": "± 106892565",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/16",
            "value": 13893532992,
            "range": "± 210226411",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/8",
            "value": 46314170,
            "range": "± 124159",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/9",
            "value": 69937306,
            "range": "± 893119",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/10",
            "value": 115744073,
            "range": "± 368536",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/11",
            "value": 194231584,
            "range": "± 595818",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/12",
            "value": 350003765,
            "range": "± 750221",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/13",
            "value": 641880381,
            "range": "± 1983778",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/14",
            "value": 1220807967,
            "range": "± 6817412",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/15",
            "value": 2298818770,
            "range": "± 6213188",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/16",
            "value": 4438017277,
            "range": "± 14214953",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/8",
            "value": 1418180,
            "range": "± 12071",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/9",
            "value": 2064683,
            "range": "± 24134",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/10",
            "value": 3261733,
            "range": "± 30916",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/11",
            "value": 5653947,
            "range": "± 53286",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/12",
            "value": 10476039,
            "range": "± 172033",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/13",
            "value": 17664382,
            "range": "± 284088",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/14",
            "value": 32096026,
            "range": "± 485594",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/15",
            "value": 60746291,
            "range": "± 912880",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/16",
            "value": 126503787,
            "range": "± 1012728",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/1",
            "value": 5651215,
            "range": "± 366659",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/2",
            "value": 5727032,
            "range": "± 62334",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/16",
            "value": 6838072,
            "range": "± 48807",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/64",
            "value": 10826220,
            "range": "± 123478",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/1",
            "value": 5654596,
            "range": "± 79111",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/8",
            "value": 6512842,
            "range": "± 105730",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/64",
            "value": 13554317,
            "range": "± 175721",
            "unit": "ns/iter"
          }
        ]
      },
      {
        "commit": {
          "author": {
            "email": "jack@zodl.com",
            "name": "Jack Grigg",
            "username": "str4d"
          },
          "committer": {
            "email": "noreply@github.com",
            "name": "GitHub",
            "username": "web-flow"
          },
          "distinct": true,
          "id": "f11a2a34be2312c78566459d72101304db9a2158",
          "message": "Merge pull request #1036 from zcash/lean-circuits\n\nAdd Lean circuit transcriber and gadget library",
          "timestamp": "2026-12-27T01:44:41Z",
          "tree_id": "565910b3620d249f4ee05f2630ae464a7800005b",
          "url": "https://github.com/zcash/halo2/commit/f11a2a34be2312c78566459d72101304db9a2158"
        },
        "date": 1798338315443,
        "tool": "cargo",
        "benches": [
          {
            "name": "WIDTH = 3, RATE = 2-prover",
            "value": 56760955,
            "range": "± 2711918",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 3, RATE = 2-verifier",
            "value": 1395304,
            "range": "± 14216",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-prover",
            "value": 101863943,
            "range": "± 2862379",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-verifier",
            "value": 1695531,
            "range": "± 170949",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-prover",
            "value": 129125370,
            "range": "± 941128",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-verifier",
            "value": 1859695,
            "range": "± 11788",
            "unit": "ns/iter"
          },
          {
            "name": "Poseidon/2-to-1",
            "value": 18022,
            "range": "± 113",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/510",
            "value": 105969,
            "range": "± 928",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/510",
            "value": 107805,
            "range": "± 438",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/510",
            "value": 194024,
            "range": "± 1598",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/510",
            "value": 194026,
            "range": "± 990",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/520",
            "value": 108003,
            "range": "± 617",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/520",
            "value": 109805,
            "range": "± 971",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/520",
            "value": 196290,
            "range": "± 1529",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/520",
            "value": 196166,
            "range": "± 1937",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/1086",
            "value": 225928,
            "range": "± 1761",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/1086",
            "value": 227786,
            "range": "± 1027",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/1086",
            "value": 314490,
            "range": "± 1284",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/1086",
            "value": 314529,
            "range": "± 3180",
            "unit": "ns/iter"
          },
          {
            "name": "double-and-add",
            "value": 2337008,
            "range": "± 74177",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/14",
            "value": 6050857,
            "range": "± 13319",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/15",
            "value": 12577315,
            "range": "± 30497",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/16",
            "value": 25517267,
            "range": "± 73259",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/17",
            "value": 57182114,
            "range": "± 743044",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/18",
            "value": 115368200,
            "range": "± 1924882",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/3",
            "value": 8487,
            "range": "± 970",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/4",
            "value": 8707,
            "range": "± 1461",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/5",
            "value": 11649,
            "range": "± 146",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/6",
            "value": 15704,
            "range": "± 477",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/7",
            "value": 24242,
            "range": "± 1628",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/8",
            "value": 38889,
            "range": "± 2019",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/9",
            "value": 82444,
            "range": "± 1992",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/10",
            "value": 151193,
            "range": "± 2300",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/11",
            "value": 280128,
            "range": "± 3035",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/12",
            "value": 548450,
            "range": "± 59468",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/13",
            "value": 1108776,
            "range": "± 12597",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/14",
            "value": 2300628,
            "range": "± 26887",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/15",
            "value": 4815121,
            "range": "± 72144",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/16",
            "value": 10106483,
            "range": "± 142771",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/17",
            "value": 21084878,
            "range": "± 1372163",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/18",
            "value": 44370426,
            "range": "± 888543",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Pallas",
            "value": 22154,
            "range": "± 96",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Vesta",
            "value": 22249,
            "range": "± 122",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/1",
            "value": 146812,
            "range": "± 433",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/1",
            "value": 52840,
            "range": "± 115",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2",
            "value": 189261,
            "range": "± 1335",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2",
            "value": 75301,
            "range": "± 150",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/8",
            "value": 1211014,
            "range": "± 7154",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/8",
            "value": 207927,
            "range": "± 2674",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/16",
            "value": 1305313,
            "range": "± 8559",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/16",
            "value": 275887,
            "range": "± 7981",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/32",
            "value": 1209737,
            "range": "± 11590",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/32",
            "value": 483802,
            "range": "± 9864",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/64",
            "value": 1317650,
            "range": "± 6482",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/64",
            "value": 528511,
            "range": "± 6584",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2048",
            "value": 11460779,
            "range": "± 106212",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2048",
            "value": 6114569,
            "range": "± 30246",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/1",
            "value": 139680,
            "range": "± 531",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/1",
            "value": 53094,
            "range": "± 156",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2",
            "value": 192706,
            "range": "± 1451",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2",
            "value": 75370,
            "range": "± 200",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/8",
            "value": 1214354,
            "range": "± 6927",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/8",
            "value": 212247,
            "range": "± 1452",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/16",
            "value": 1314861,
            "range": "± 11812",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/16",
            "value": 279522,
            "range": "± 15921",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/32",
            "value": 1212643,
            "range": "± 10324",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/32",
            "value": 570967,
            "range": "± 18275",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/64",
            "value": 1320243,
            "range": "± 5410",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/64",
            "value": 526133,
            "range": "± 4514",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2048",
            "value": 11491938,
            "range": "± 94759",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2048",
            "value": 6118091,
            "range": "± 52873",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/8",
            "value": 2540305,
            "range": "± 31436",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/9",
            "value": 3903570,
            "range": "± 24614",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/10",
            "value": 6950836,
            "range": "± 54383",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/11",
            "value": 11506386,
            "range": "± 68726",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/12",
            "value": 21064898,
            "range": "± 680756",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/13",
            "value": 37314254,
            "range": "± 590393",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/14",
            "value": 71577379,
            "range": "± 2189721",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/15",
            "value": 127810768,
            "range": "± 4583592",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/8",
            "value": 48682150,
            "range": "± 4685714",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/9",
            "value": 96336829,
            "range": "± 980391",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/10",
            "value": 199935217,
            "range": "± 3455844",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/11",
            "value": 410484907,
            "range": "± 7862723",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/12",
            "value": 869727624,
            "range": "± 19979239",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/13",
            "value": 1810456446,
            "range": "± 21457116",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/14",
            "value": 3820361287,
            "range": "± 108150682",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/15",
            "value": 8026866090,
            "range": "± 143359109",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/16",
            "value": 16930349678,
            "range": "± 350086245",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/8",
            "value": 56363842,
            "range": "± 170784",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/9",
            "value": 85146849,
            "range": "± 7170211",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/10",
            "value": 142425731,
            "range": "± 443291",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/11",
            "value": 239324845,
            "range": "± 498449",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/12",
            "value": 431158641,
            "range": "± 1374907",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/13",
            "value": 796178998,
            "range": "± 66913804",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/14",
            "value": 1520738216,
            "range": "± 5864328",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/15",
            "value": 2847730494,
            "range": "± 118939525",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/16",
            "value": 5477946136,
            "range": "± 93503933",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/8",
            "value": 1712986,
            "range": "± 11360",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/9",
            "value": 2492575,
            "range": "± 29117",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/10",
            "value": 3874812,
            "range": "± 62606",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/11",
            "value": 6677632,
            "range": "± 81830",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/12",
            "value": 12773865,
            "range": "± 221207",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/13",
            "value": 21152092,
            "range": "± 290345",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/14",
            "value": 38257269,
            "range": "± 3821343",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/15",
            "value": 71801181,
            "range": "± 1331266",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/16",
            "value": 149136772,
            "range": "± 8952900",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/1",
            "value": 6676153,
            "range": "± 66895",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/2",
            "value": 6756647,
            "range": "± 63467",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/16",
            "value": 8159921,
            "range": "± 61934",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/64",
            "value": 13144703,
            "range": "± 149150",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/1",
            "value": 6685078,
            "range": "± 92313",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/8",
            "value": 7711488,
            "range": "± 121380",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/64",
            "value": 16272819,
            "range": "± 229294",
            "unit": "ns/iter"
          }
        ]
      },
      {
        "commit": {
          "author": {
            "email": "jack@zodl.com",
            "name": "Jack Grigg",
            "username": "str4d"
          },
          "committer": {
            "email": "noreply@github.com",
            "name": "GitHub",
            "username": "web-flow"
          },
          "distinct": true,
          "id": "a058d93c7aa01cd619be62ce97c42402d8d6ee74",
          "message": "Merge pull request #1065 from zcash/binary-circuits\n\nAdd support for binary circuits",
          "timestamp": "2026-12-29T00:58:41Z",
          "tree_id": "577b2938deed90ba095c9c085b8d6165744125dc",
          "url": "https://github.com/zcash/halo2/commit/a058d93c7aa01cd619be62ce97c42402d8d6ee74"
        },
        "date": 1798507786109,
        "tool": "cargo",
        "benches": [
          {
            "name": "WIDTH = 3, RATE = 2-prover",
            "value": 33139627,
            "range": "± 510481",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 3, RATE = 2-verifier",
            "value": 738530,
            "range": "± 15973",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-prover",
            "value": 61355504,
            "range": "± 1398846",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 9, RATE = 8-verifier",
            "value": 902898,
            "range": "± 9257",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-prover",
            "value": 77760993,
            "range": "± 816585",
            "unit": "ns/iter"
          },
          {
            "name": "WIDTH = 12, RATE = 11-verifier",
            "value": 990476,
            "range": "± 16819",
            "unit": "ns/iter"
          },
          {
            "name": "Poseidon/2-to-1",
            "value": 9414,
            "range": "± 118",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/510",
            "value": 63295,
            "range": "± 1163",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/510",
            "value": 65495,
            "range": "± 828",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/510",
            "value": 114606,
            "range": "± 931",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/510",
            "value": 114435,
            "range": "± 2438",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/520",
            "value": 65653,
            "range": "± 726",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/520",
            "value": 65721,
            "range": "± 837",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/520",
            "value": 115645,
            "range": "± 1660",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/520",
            "value": 116303,
            "range": "± 1550",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash-to-point/1086",
            "value": 134973,
            "range": "± 1027",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/hash/1086",
            "value": 136191,
            "range": "± 1752",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/commit/1086",
            "value": 186212,
            "range": "± 1053",
            "unit": "ns/iter"
          },
          {
            "name": "Sinsemilla/short-commit/1086",
            "value": 186170,
            "range": "± 1153",
            "unit": "ns/iter"
          },
          {
            "name": "double-and-add",
            "value": 1390098,
            "range": "± 15376",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/14",
            "value": 3296513,
            "range": "± 30811",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/15",
            "value": 7271367,
            "range": "± 29341",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/16",
            "value": 14931829,
            "range": "± 111638",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/17",
            "value": 31771709,
            "range": "± 502092",
            "unit": "ns/iter"
          },
          {
            "name": "dev-lookup/18",
            "value": 67779169,
            "range": "± 632048",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/3",
            "value": 5716,
            "range": "± 436",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/4",
            "value": 5957,
            "range": "± 491",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/5",
            "value": 7185,
            "range": "± 405",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/6",
            "value": 9444,
            "range": "± 174",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/7",
            "value": 14085,
            "range": "± 307",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/8",
            "value": 22068,
            "range": "± 402",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/9",
            "value": 40829,
            "range": "± 2215",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/10",
            "value": 85786,
            "range": "± 1755",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/11",
            "value": 163145,
            "range": "± 3345",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/12",
            "value": 313103,
            "range": "± 17848",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/13",
            "value": 621649,
            "range": "± 12584",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/14",
            "value": 1274641,
            "range": "± 25315",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/15",
            "value": 2668939,
            "range": "± 35095",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/16",
            "value": 5551364,
            "range": "± 68914",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/17",
            "value": 11655834,
            "range": "± 196027",
            "unit": "ns/iter"
          },
          {
            "name": "fft/k/18",
            "value": 24479357,
            "range": "± 417577",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Pallas",
            "value": 11984,
            "range": "± 95",
            "unit": "ns/iter"
          },
          {
            "name": "hash-to-curve/Vesta",
            "value": 11733,
            "range": "± 131",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/1",
            "value": 90941,
            "range": "± 906",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/1",
            "value": 30929,
            "range": "± 386",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2",
            "value": 121161,
            "range": "± 497",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2",
            "value": 43466,
            "range": "± 255",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/8",
            "value": 681982,
            "range": "± 7686",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/8",
            "value": 106004,
            "range": "± 1643",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/16",
            "value": 734804,
            "range": "± 11116",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/16",
            "value": 153543,
            "range": "± 2516",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/32",
            "value": 669990,
            "range": "± 7721",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/32",
            "value": 269805,
            "range": "± 6827",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/64",
            "value": 722627,
            "range": "± 5754",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/64",
            "value": 280930,
            "range": "± 5405",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/generic/2048",
            "value": 6074098,
            "range": "± 66429",
            "unit": "ns/iter"
          },
          {
            "name": "msm/pallas/hooked/2048",
            "value": 3329458,
            "range": "± 41618",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/1",
            "value": 88172,
            "range": "± 1517",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/1",
            "value": 29997,
            "range": "± 210",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2",
            "value": 118898,
            "range": "± 1464",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2",
            "value": 43826,
            "range": "± 814",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/8",
            "value": 680486,
            "range": "± 5385",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/8",
            "value": 97452,
            "range": "± 937",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/16",
            "value": 731678,
            "range": "± 12987",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/16",
            "value": 189744,
            "range": "± 4772",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/32",
            "value": 668800,
            "range": "± 9930",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/32",
            "value": 329206,
            "range": "± 13797",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/64",
            "value": 721752,
            "range": "± 6125",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/64",
            "value": 281152,
            "range": "± 3099",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/generic/2048",
            "value": 6071854,
            "range": "± 47684",
            "unit": "ns/iter"
          },
          {
            "name": "msm/vesta/hooked/2048",
            "value": 3327742,
            "range": "± 37173",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/8",
            "value": 1360536,
            "range": "± 34796",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/9",
            "value": 2081935,
            "range": "± 24914",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/10",
            "value": 3658096,
            "range": "± 47881",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/11",
            "value": 6075817,
            "range": "± 49606",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/12",
            "value": 11070574,
            "range": "± 159687",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/13",
            "value": 19766667,
            "range": "± 284500",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/14",
            "value": 37919472,
            "range": "± 604242",
            "unit": "ns/iter"
          },
          {
            "name": "msm/k/15",
            "value": 66786816,
            "range": "± 867102",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/8",
            "value": 26129600,
            "range": "± 694168",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/9",
            "value": 52857694,
            "range": "± 749506",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/10",
            "value": 108515587,
            "range": "± 2043522",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/11",
            "value": 227590255,
            "range": "± 4891010",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/12",
            "value": 469065490,
            "range": "± 10587962",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/13",
            "value": 990929259,
            "range": "± 26094181",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/14",
            "value": 2086991522,
            "range": "± 48194923",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/15",
            "value": 4382385256,
            "range": "± 83080630",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-keygen/16",
            "value": 9167129873,
            "range": "± 176880279",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/8",
            "value": 30628125,
            "range": "± 141993",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/9",
            "value": 46182736,
            "range": "± 377907",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/10",
            "value": 76694883,
            "range": "± 318947",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/11",
            "value": 128895539,
            "range": "± 940322",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/12",
            "value": 231108112,
            "range": "± 2300363",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/13",
            "value": 426842029,
            "range": "± 1381768",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/14",
            "value": 817050873,
            "range": "± 5689041",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/15",
            "value": 1532695082,
            "range": "± 10443949",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-prover/16",
            "value": 2957900625,
            "range": "± 14232339",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/8",
            "value": 900564,
            "range": "± 20639",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/9",
            "value": 1329583,
            "range": "± 18186",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/10",
            "value": 2076605,
            "range": "± 37771",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/11",
            "value": 3594501,
            "range": "± 49259",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/12",
            "value": 6756004,
            "range": "± 123007",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/13",
            "value": 11327888,
            "range": "± 303925",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/14",
            "value": 20546082,
            "range": "± 305541",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/15",
            "value": 39012440,
            "range": "± 588183",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier/16",
            "value": 83369173,
            "range": "± 1206921",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/1",
            "value": 3616733,
            "range": "± 47452",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/2",
            "value": 3672077,
            "range": "± 60760",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/16",
            "value": 4385805,
            "range": "± 61120",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-orchard-shaped/actions/64",
            "value": 6958921,
            "range": "± 81077",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/1",
            "value": 3618917,
            "range": "± 53948",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/8",
            "value": 4161155,
            "range": "± 94349",
            "unit": "ns/iter"
          },
          {
            "name": "plonk-verifier-batch/proofs/64",
            "value": 8689914,
            "range": "± 133003",
            "unit": "ns/iter"
          }
        ]
      }
    ]
  }
}