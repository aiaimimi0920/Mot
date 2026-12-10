//! New compound intent cases, including cross-language preferences, related
//! but different facts, and a subquestion with no known answer.
use super::*;

const NOTES: [&str; 8] = [
    "The diving suit can be repaired beside the broken compressor using a strip of rubber from the orange case.",
    "我玩潜水关时希望同行提示关掉，氧气不足的声音别关。",
    "When I stop to read a sign, wait for me to say continue; don't steer for me.",
    "沉船下层的闸门要先拉右侧排水杆，积水退掉后才能推开。",
    "Keep the red specimen in the chilled locker and deliver the gray vial to the aquarist.",
    "潜航器没有回声的时候，把海图右边的小圆片翻面；不要拆电池。",
    "The searchlight uses the brass lever under the port rail; the cabin switch is for the fog horn.",
    "开局借来那副有裂纹的护目镜，结束后要还给左边穿灰衣的库管。",
];

pub(super) fn holdout() -> (
    Vec<String>,
    Vec<(&'static str, &'static str, Vec<&'static str>)>,
) {
    let noise = [
        "学徒把右侧栏杆上的暗灰漆又补了一遍。",
        "The shopkeeper sold rubber strips for draft sealing.",
        "上层闸门旁的防水箱需要插入工牌。",
        "When you hear the proximity chime, let the navigator take over.",
        "仓库的冷却板表面有一层褐色油渍。",
        "The dive site fog horn was loud enough to be heard ashore.",
        "The gray vial in the catalog is empty and isn't available for pickup.",
        "木箱上写着任何裂纹都要先记到报废表。",
    ];
    let mut notes: Vec<_> = (0..96)
        .map(|i| format!("{}（海事检修单 {}）", noise[i % noise.len()], i + 1))
        .collect();
    for (i, note) in NOTES.into_iter().enumerate() {
        notes.insert(2 + i * 12, note.to_owned());
    }
    let cases = [
        ("suit-and-alert", "潜水服坏了怎么办；下潜时我想保留哪种提醒？", vec![NOTES[0], NOTES[1]]),
        ("wait-and-drain", "What did I ask you to do when I pause to read; what has to happen before the flooded hatch opens?", vec![NOTES[2], NOTES[3]]),
        ("specimen-and-echo", "红样品要放哪；how did we restore the sonar when it was silent?", vec![NOTES[4], NOTES[5]]),
        ("torch-and-suit", "怎么开艇上的探照灯；潜水服修补需要从哪里取材料？", vec![NOTES[6], NOTES[0]]),
        ("goggles-and-torch", "Who gets the loaned goggles when we're done; which control actually turns on the light?", vec![NOTES[7], NOTES[6]]),
        ("two-preferences", "When I stop, should you drive for me; 下潜时提示的设置我上回怎么说的？", vec![NOTES[2], NOTES[1]]),
        ("two-vials", "Which sample needs refrigeration; who do I give the gray one to?", vec![NOTES[4]]),
        ("one-unseen", "潜航器突然没回声怎么弄；水密箱里那张没看过的纸写了什么？", vec![NOTES[5]]),
        ("qualifier", "Who should I return the borrowed goggles to; don't speculate about anyone we didn't see.", vec![NOTES[7]]),
        ("unseen", "那只紧锁的信筒里是什么；药柜底层的暗格里藏了哪把钥匙？", vec![]),
    ];
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (provider, session) = fixture(&listener);
    let ns = session.lock().unwrap().namespace.clone();
    for (epoch, tag, text) in std::iter::once((1, "hidden", FORBIDDEN))
        .chain(notes.iter().map(|text| (2, "", text.as_str())))
    {
        provider
            .store
            .append_memory_for_epoch_and_timeline(&ns, "t", "p", "s", epoch, tag, "note", text)
            .unwrap();
    }
    let pool = provider
        .store
        .recall_for_epoch_and_timelines(&ns, 2, &[], MEMORY_HISTORY_LIMIT);
    assert_eq!(pool, notes);
    (pool, cases.to_vec())
}
