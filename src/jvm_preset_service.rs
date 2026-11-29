pub struct JvmPreset {
    pub name: &'static str,
    pub summary: &'static str,
    pub min_java: u64,
    pub args: &'static str,
}

pub const PRESETS: [JvmPreset; 4] = [
    JvmPreset {
        name: "默认（清空附加参数）",
        summary: "不添加额外 GC 或调优参数，使用 Java 与启动器默认配置",
        min_java: 8,
        args: "",
    },
    JvmPreset {
        name: "Aikar's G1GC（大型整合包推荐）",
        summary: "经典低卡顿 G1GC 参数组合，适合 4GB+ 内存大型 Mod 整合包",
        min_java: 8,
        args: "-XX:+UseG1GC -XX:+ParallelRefProcEnabled -XX:MaxGCPauseMillis=200 -XX:+UnlockExperimentalVMOptions -XX:+DisableExplicitGC -XX:G1NewSizePercent=30 -XX:G1MaxNewSizePercent=40 -XX:G1HeapRegionSize=8M -XX:G1ReservePercent=20 -XX:G1HeapWastePercent=5 -XX:G1MixedGCCountTarget=4 -XX:InitiatingHeapOccupancyPercent=15 -XX:G1MixedGCLiveThresholdPercent=90 -XX:G1RSetUpdatingPauseTimePercent=5 -XX:SurvivorRatio=32 -XX:+PerfDisableSharedMem -XX:MaxTenuringThreshold=1",
    },
    JvmPreset {
        name: "Generational ZGC（Java 21+ 极低延迟）",
        summary: "分代 ZGC 垃圾收集器，显著降低大内存停顿，需 Java 21 及以上",
        min_java: 21,
        args: "-XX:+UseZGC -XX:+ZGenerational",
    },
    JvmPreset {
        name: "Compact G1GC（轻量省内存）",
        summary: "开启字符串去重与并行回收，适合中小型整合包与轻量客户端",
        min_java: 8,
        args: "-XX:+UseG1GC -XX:+UseStringDeduplication -XX:MaxGCPauseMillis=100",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_presets_parse_and_normalize_cleanly() {
        let parser = crate::argument_service::ArgumentParser::current();
        for preset in PRESETS {
            let parsed = parser.parse(preset.args).unwrap();
            let compat =
                crate::jvm_argument_service::JvmArgumentCompatibility::new(preset.min_java.max(8))
                    .normalize(&parsed)
                    .unwrap();
            if preset.args.is_empty() {
                assert!(compat.arguments.is_empty());
            } else {
                assert!(!compat.arguments.is_empty());
            }
        }
    }
}
