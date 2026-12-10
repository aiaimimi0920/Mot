//! Held-out greenhouse questions: noisy annotations and distinct numeric facts.
use super::*;

#[test]
#[ignore = "requires a local Ollama Qwen model; see docs/VCP_MEMORY_ADOPTION_PLAN.md"]
fn memory_semantic_prompt_diversity_compares_real_provider_path() {
    use super::super::super::super::{
        goal_ranks::GoalRanks, select_ranked, select_with_rankers_and_diversity, Ranking,
    };
    let address =
        std::env::var("MOT_EVAL_OLLAMA_ADDRESS").expect("MOT_EVAL_OLLAMA_ADDRESS not set");
    let (observatory, observations) = frontier_eval::observatory();
    let (shipyard, repairs) = holdout::shipyard();
    let (greenhouse, specimens) = greenhouse();
    let mut gain = 0;
    for (name, pool, cases) in [
        ("observatory", observatory, observations),
        ("shipyard", shipyard, repairs),
        ("greenhouse", greenhouse, specimens),
    ] {
        let remote = model(&address);
        warm(&remote, &pool);
        let mut baseline_hits = 0;
        let mut results = Delta::default();
        for (id, command, target) in cases {
            let attempt = remote.start("long-semantic", &|| true).unwrap();
            let mut ranks = GoalRanks::default();
            let out = select_ranked(
                pool.clone(),
                command,
                "",
                Ranking::Remote(&attempt, Some(&mut ranks)),
            );
            assert!(!ranks.vector.is_empty(), "{name}/{id} fell back");
            let baseline = select_with_rankers_and_diversity(
                pool.clone(),
                command,
                "",
                |records| ranks.replay_vector(records),
                |_, _| false,
                true,
                false,
            );
            baseline_hits += Score::default().add(&baseline, &target, &pool);
            Score::default().add(&out, &target, &pool);
            results.record_diversity(&baseline, &out, &target);
        }
        eprintln!(
            "PROMPT_DIVERSITY_HOT {name} baseline={baseline_hits} revised={}/{} losses={} other={} unknown_changes={}",
            results.hits, results.possible, results.losses, results.other, results.unknown_changes
        );
        assert_eq!(results.losses, 0, "{name}");
        gain += results.hits - baseline_hits;
    }
    assert!(gain > 0, "no improvement from the real Provider selector");
}

pub(super) fn greenhouse() -> (Vec<String>, Vec<Case<'static>>) {
    let facts = [
        "北棚缺水时先把棉绳拉直，水槽不用加满。",
        "The real seed tray clip is pinned underneath the wooden bluebird; the shelf has display clips.",
        "The lower cultivation cabinet holds at 27 percent humidity; the upper cabinet holds at 72.",
        "旧花盆上的红线只表示演示水位，往苗床放水要对准黄色短线。",
        "Please let me try one graft before explaining the method; only point to the cut to start.",
        "Fill the emergency heater with two gray fuel blocks after it cools, not the white clay shapes.",
        "温室开放之前，把恢复标签贴在银色小门背面，不是外面的牌子。",
        "温室检修后南阀开启时间改成 36 秒。（管理员记录 5）",
        "温室检修后北阀开启时间改成 63 秒。（管理员记录 6）",
    ];
    let repeated = [
        "育苗夹登记完要还到门边的木盒。",
        "The empty irrigation channel was painted red to match the practice cylinders.",
        "棉绳样品随银门清单锁进值班柜。",
        "The white clay blocks are used to prop up empty trays.",
        "花盆的展示标签用黄绳扎好，不要剪断。",
        "The upper cabinet contains a wooden cricket model.",
        "捆绑枝条的线圈在剪刀旁边。",
        "A visitor used a red clip to hold the instruction sheet against the wooden bird.",
    ];
    let mut pool: Vec<_> = (0..132)
        .map(|i| {
            let text = repeated[(i + i / 11) % repeated.len()];
            if text.is_ascii() {
                format!("{text} (round {}, check {})", i + 1, i / 3)
            } else {
                format!("{text}（实习台账 {}, 组 {}）", i + 1, i / 3)
            }
        })
        .collect();
    for (i, fact) in facts.iter().enumerate() {
        pool.insert(6 + 13 * i, (*fact).to_owned());
    }
    let cases = [
        (
            "wick",
            "How do I get water moving in the northern greenhouse?",
            vec![facts[0]],
        ),
        (
            "clip",
            "育苗盘真的固定扣藏哪了？不要架子上的。",
            vec![facts[1]],
        ),
        (
            "humidity",
            "下面那层保湿多少？别拿上层的数混过来。",
            vec![facts[2]],
        ),
        (
            "line",
            "Which mark do I actually fill to before watering the seedlings?",
            vec![facts[3]],
        ),
        (
            "graft",
            "我接枝卡壳时，你一开始应该提示到什么程度？",
            vec![facts[4]],
        ),
        (
            "heater",
            "应急炉冷了以后填什么？另一种块别误报。",
            vec![facts[5]],
        ),
        (
            "label",
            "Where does the recovery tag go before we reopen?",
            vec![facts[6]],
        ),
        (
            "valves",
            "南阀开多久？After the fix, how long is the north valve open?",
            vec![facts[7], facts[8]],
        ),
        ("numeric", "63 秒指哪一侧阀门？", vec![facts[8]]),
        (
            "unopened",
            "What did the visiting judge write in the locked scorebook?",
            vec![],
        ),
    ];
    (pool, cases.to_vec())
}
