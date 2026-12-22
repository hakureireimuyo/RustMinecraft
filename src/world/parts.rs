//! 产品总装标准件加载入口：从 `assets/parts/` 装载工厂定型的自然基底与动态环境部件。
//!
//! 行为约定（遵循 `AGENT.md` 数据校验规则）：
//! - 当 `assets/parts/<name>.part` 尚未生成时，使用内置第 1 代保底规格（确保在任何部件进度下都能总装运行）；
//! - 一旦文件存在，则严格校验魔数、版本、标志位、末尾字节与插槽契约门禁；任何损坏或契约不合规一律显式报错，绝不静默退回默认值。

use std::path::{Path, PathBuf};

use mc_nature::{DynamicPart, FoundationPart};

pub const FOUNDATION_PART_FILE: &str = "foundation.part";
pub const DYNAMIC_PART_FILE: &str = "dynamic.part";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AssembledNature {
    pub foundation: FoundationPart,
    pub dynamic: DynamicPart,
}

pub fn parts_dir() -> PathBuf {
    crate::assets::root_for("parts").join("parts")
}

pub fn load_from_dir(dir: &Path) -> Result<AssembledNature, String> {
    let foundation_path = dir.join(FOUNDATION_PART_FILE);
    let foundation = if foundation_path.exists() {
        FoundationPart::load(&foundation_path)?
    } else {
        FoundationPart::default()
    };

    let dynamic_path = dir.join(DYNAMIC_PART_FILE);
    let dynamic = if dynamic_path.exists() {
        DynamicPart::load(&dynamic_path)?
    } else {
        DynamicPart::default()
    };

    Ok(AssembledNature {
        foundation,
        dynamic,
    })
}

pub fn load_assembled() -> Result<AssembledNature, String> {
    load_from_dir(&parts_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_dir_uses_baseline_parts_while_corrupt_part_fails_explicitly() {
        let dir = std::env::temp_dir().join(format!("mc-parts-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load_from_dir(&dir).unwrap(), AssembledNature::default());

        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join(FOUNDATION_PART_FILE);
        std::fs::write(&bad, b"corrupt").unwrap();
        assert!(load_from_dir(&dir).is_err());

        let mut custom = FoundationPart::default();
        custom.revision = 2;
        custom.params.rain_shadow_loss = 0.40;
        custom.save(&bad).unwrap();
        let loaded = load_from_dir(&dir).unwrap();
        assert_eq!(loaded.foundation.revision, 2);
        assert_eq!(loaded.foundation.params.rain_shadow_loss, 0.40);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
