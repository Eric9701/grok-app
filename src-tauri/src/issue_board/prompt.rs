//! Execution prompt. The issue status is not decided here.

use super::model::{category_prompt_label, Agent, Category, Comment, Issue, Project};

pub fn execution_prompt(
    project: Option<&Project>,
    issue: &Issue,
    comments: &[Comment],
    agent: &Agent,
    category_label: &str,
    has_wiki: bool,
) -> String {
    let mut out = String::new();
    if let Some(project) = project {
        out.push_str("# 项目\n");
        out.push_str(&project.name);
        out.push('\n');
        if !project.description.trim().is_empty() {
            out.push_str(project.description.trim());
            out.push('\n');
        }
        if !project.cwd.trim().is_empty() {
            out.push_str("工作目录：");
            out.push_str(project.cwd.trim());
            out.push('\n');
        }
        out.push('\n');
    }
    out.push_str("# 任务 ");
    out.push_str(&issue.key);
    out.push('\n');
    out.push_str(&issue.title);
    out.push('\n');
    if !issue.description.trim().is_empty() {
        out.push_str(issue.description.trim());
        out.push('\n');
    }
    out.push_str("当前状态：");
    out.push_str(&issue.status);
    out.push('\n');
    out.push_str("分类：");
    out.push_str(category_label.trim());
    out.push_str("\n\n");
    if !comments.is_empty() {
        out.push_str("# 评论\n");
        for comment in comments {
            out.push_str("- ");
            out.push_str(&comment.actor);
            out.push_str("：");
            out.push_str(comment.body.trim());
            out.push('\n');
        }
        out.push('\n');
    }
    out.push_str("# 你的工作\n");
    if !agent.instructions.trim().is_empty() {
        out.push_str(agent.instructions.trim());
        out.push_str("\n\n");
    }
    out.push_str(
        "用 atlas-issues 的 MCP 汇报。交付时调用 issue_status 把状态改为 in_review，并用 issue_comment 写下结果。不要把任务改成 done。一次运行结束不等于任务完成。",
    );
    if has_wiki {
        out.push_str(
            "\n若 atlas-wiki 可用，动手前用 wiki_search 检索当前项目的决策、踩坑和项目经验。搜不到就当没有，不要编造路径。命中的页面路径写进 issue_comment。不要直接修改知识库的 wiki/ 页面。",
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> (Project, Issue, Agent) {
        let project = Project {
            id: "p".into(),
            name: "站点".into(),
            description: "保持接口稳定".into(),
            cwd: "/work/site".into(),
            created_at_ms: 1,
            updated_at_ms: 1,
        };
        let issue = Issue {
            id: "i".into(),
            number: 3,
            key: "T-3".into(),
            project_id: Some("p".into()),
            title: "修复登录".into(),
            description: "空密码被接受".into(),
            status: "in_progress".into(),
            assignee_id: Some("ag".into()),
            priority: "high".into(),
            category_id: "bugfix".into(),
            created_at_ms: 1,
            updated_at_ms: 1,
        };
        let agent = Agent {
            id: "ag".into(),
            name: "修复".into(),
            instructions: "先写失败测试".into(),
            runtime_profile_id: String::new(),
            model: String::new(),
            max_concurrent: 1,
            created_at_ms: 1,
            updated_at_ms: 1,
        };
        (project, issue, agent)
    }

    #[test]
    fn prompt_carries_project_issue_and_delivery_rule() {
        let (project, issue, agent) = sample();
        let label = category_prompt_label(&Category {
            id: "bugfix".into(),
            name: String::new(),
            sort_order: 3,
            swatch: "rose".into(),
            created_at_ms: 1,
            updated_at_ms: 1,
        });
        let text = execution_prompt(Some(&project), &issue, &[], &agent, &label, false);
        assert!(text.contains("站点"));
        assert!(text.contains("保持接口稳定"));
        assert!(text.contains("T-3"));
        assert!(text.contains("分类：改 bug"));
        assert!(text.contains("先写失败测试"));
        assert!(text.contains("in_review"));
        assert!(text.contains("不要把任务改成 done"));
        let renamed = category_prompt_label(&Category {
            id: "bugfix".into(),
            name: "线上故障".into(),
            sort_order: 3,
            swatch: "rose".into(),
            created_at_ms: 1,
            updated_at_ms: 1,
        });
        assert!(execution_prompt(None, &issue, &[], &agent, &renamed, false).contains("分类：线上故障"));
        let with_wiki = execution_prompt(Some(&project), &issue, &[], &agent, &label, true);
        assert!(with_wiki.contains("wiki_search"));
        assert!(with_wiki.contains("不要直接修改知识库"));
    }
}
