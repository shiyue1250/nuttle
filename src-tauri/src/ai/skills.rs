//! 把配方装成 Claude Code 技能：`<Claude 配置目录>/skills/nuttle-<平台>-<配方>/SKILL.md`。
//! 能力仍然只走 MCP 工具；技能只是「按什么顺序调囤囤鼠工具」的说明，换一个在 Claude Code 里更顺手的入口。
//! 这是囤囤鼠唯一写到数据目录之外的地方，所以只在用户点击时写，且只动带自己标记的目录。

use std::path::{Path, PathBuf};

/// 写进 SKILL.md frontmatter 的标记：认得出是囤囤鼠装的，才敢覆盖或删除
const MARK: &str = "nuttle-recipe:";

/// 技能目录：测试钩子 NUTTLE_SKILLS_DIR > CLAUDE_CONFIG_DIR/skills > 用户主目录/.claude/skills
pub fn root() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("NUTTLE_SKILLS_DIR") {
        return Some(d.into());
    }
    let base = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| {
        std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(|h| PathBuf::from(h).join(".claude"))
    })?;
    Some(base.join("skills"))
}

/// 配方 id → 技能名 / MCP 提示名：`xiaohongshu/comment-insight` → `nuttle-xiaohongshu-comment-insight`
pub fn skill_name(recipe_id: &str) -> String {
    // 不属于平台的配方：`nuttle/assess` → `nuttle-assess`，不叠两个 nuttle
    let id = recipe_id.strip_prefix("nuttle/").unwrap_or(recipe_id);
    format!("nuttle-{}", id.replace('/', "-"))
}

fn marked_id(skill_md: &str) -> Option<String> {
    skill_md.lines().find_map(|l| l.trim().strip_prefix(MARK)).map(|id| id.trim().to_string())
}

fn yaml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// SKILL.md 全文：描述 = 标题 + 配方开头那段说明 + 依赖囤囤鼠 MCP 的提示（Claude 按描述决定何时启用）
pub fn render(recipe_id: &str, title: &str, md: &str) -> String {
    let summary: String = md
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('#'))
        .unwrap_or("")
        .chars()
        .take(300)
        .collect();
    let desc = format!(
        "{title}. {summary} Works on the user's own captured browsing data through the Nuttle MCP tools (needs the nuttle MCP server connected)."
    );
    format!(
        "---\nname: {}\ndescription: {}\nmetadata:\n  {MARK} {recipe_id}\n---\n\n{md}",
        skill_name(recipe_id),
        yaml_str(&desc)
    )
}

/// 写入（或覆盖自己装的）技能。同名但不是囤囤鼠装的：拒绝
pub fn install(root: &Path, recipe_id: &str, title: &str, md: &str) -> Result<PathBuf, String> {
    let name = skill_name(recipe_id);
    let dir = root.join(&name);
    let file = dir.join("SKILL.md");
    if file.exists() && marked_id(&std::fs::read_to_string(&file).unwrap_or_default()).as_deref() != Some(recipe_id) {
        return Err(format!("已有同名技能 {name}，不是囤囤鼠装的，不覆盖"));
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建技能目录 {}: {e}", dir.display()))?;
    std::fs::write(&file, render(recipe_id, title, md)).map_err(|e| format!("无法写入 {}: {e}", file.display()))?;
    Ok(dir)
}

/// 移除自己装的技能；不存在返回 false；同名但不是囤囤鼠装的：拒绝
pub fn remove(root: &Path, recipe_id: &str) -> Result<bool, String> {
    let name = skill_name(recipe_id);
    let dir = root.join(&name);
    let Ok(text) = std::fs::read_to_string(dir.join("SKILL.md")) else { return Ok(false) };
    if marked_id(&text).as_deref() != Some(recipe_id) {
        return Err(format!("技能 {name} 不是囤囤鼠装的，不删除"));
    }
    std::fs::remove_dir_all(&dir).map_err(|e| format!("无法删除 {}: {e}", dir.display()))?;
    Ok(true)
}

/// 已装成技能的配方 id（扫 nuttle-* 目录里带标记的 SKILL.md）
pub fn installed(root: &Path) -> Vec<String> {
    let Ok(dirs) = std::fs::read_dir(root) else { return vec![] };
    let mut ids: Vec<String> = dirs
        .filter_map(Result::ok)
        .filter(|d| d.file_name().to_string_lossy().starts_with("nuttle-"))
        .filter_map(|d| marked_id(&std::fs::read_to_string(d.path().join("SKILL.md")).ok()?))
        .collect();
    ids.sort();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_names() {
        assert_eq!(skill_name("xiaohongshu/comment-insight"), "nuttle-xiaohongshu-comment-insight");
        assert_eq!(skill_name("nuttle/assess"), "nuttle-assess");
    }

    #[test]
    fn installs_only_its_own_skills() {
        let root = std::env::temp_dir().join(format!("nuttle_skills_{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let md = "# 小红书评论洞察\n\n人翻笔记评论，Agent 边收边聚合，\"看得见\"的结论。\n\n## 需要\n";
        let dir = install(&root, "xiaohongshu/comment-insight", "小红书评论洞察", md).unwrap();
        assert!(dir.ends_with("nuttle-xiaohongshu-comment-insight"));
        let text = std::fs::read_to_string(dir.join("SKILL.md")).unwrap();
        assert!(text.starts_with("---\nname: nuttle-xiaohongshu-comment-insight\ndescription: \"小红书评论洞察. 人翻笔记评论"));
        assert!(text.contains("\\\"看得见\\\""), "描述里的引号要转义: {text}");
        assert!(text.ends_with(md));
        assert_eq!(installed(&root), vec!["xiaohongshu/comment-insight".to_string()]);
        // 自己装的可以覆盖（平台包更新时同步）
        install(&root, "xiaohongshu/comment-insight", "新标题", "# 新标题\n正文").unwrap();
        // 别人的同名技能：不覆盖、不删除，也不算进已装
        let foreign = root.join("nuttle-amazon-variation-compare");
        std::fs::create_dir_all(&foreign).unwrap();
        std::fs::write(foreign.join("SKILL.md"), "---\nname: nuttle-amazon-variation-compare\n---\n别人的").unwrap();
        assert!(install(&root, "amazon/variation-compare", "x", "y").is_err());
        assert!(remove(&root, "amazon/variation-compare").is_err());
        assert!(foreign.join("SKILL.md").exists());
        assert_eq!(installed(&root).len(), 1);
        // 移除自己的；再移除返回 false
        assert!(remove(&root, "xiaohongshu/comment-insight").unwrap());
        assert!(!remove(&root, "xiaohongshu/comment-insight").unwrap());
        std::fs::remove_dir_all(&root).ok();
    }
}
