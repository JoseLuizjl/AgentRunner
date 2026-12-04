use agent_runner_core::TaskKind;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Build,
    Fix,
    Design,
    Improve,
    Polish,
    Refactor,
    Optimize,
    Test,
    Review,
    Audit,
    Research,
    Simulate,
    Maintain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignMode {
    Audit,
    Redesign,
    Implement,
    Validate,
}

impl DesignMode {
    pub fn parse(value: &str) -> Option<DesignMode> {
        match value.to_ascii_lowercase().as_str() {
            "audit" => Some(DesignMode::Audit),
            "redesign" => Some(DesignMode::Redesign),
            "implement" => Some(DesignMode::Implement),
            "validate" => Some(DesignMode::Validate),
            _ => None,
        }
    }
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Build => "build",
            Mode::Fix => "fix",
            Mode::Design => "design",
            Mode::Improve => "improve",
            Mode::Polish => "polish",
            Mode::Refactor => "refactor",
            Mode::Optimize => "optimize",
            Mode::Test => "test",
            Mode::Review => "review",
            Mode::Audit => "audit",
            Mode::Research => "research",
            Mode::Simulate => "simulate",
            Mode::Maintain => "maintain",
        }
    }

    pub fn task_kind(self) -> TaskKind {
        match self {
            Mode::Build => TaskKind::Feature,
            Mode::Fix => TaskKind::Bug,
            Mode::Design => TaskKind::Design,
            Mode::Improve | Mode::Optimize => TaskKind::Improvement,
            Mode::Polish => TaskKind::Polish,
            Mode::Refactor => TaskKind::Refactor,
            Mode::Test => TaskKind::Test,
            Mode::Review | Mode::Audit | Mode::Research | Mode::Simulate => TaskKind::Research,
            Mode::Maintain => TaskKind::Chore,
        }
    }

    pub fn changes_code(self) -> bool {
        !matches!(
            self,
            Mode::Review | Mode::Audit | Mode::Research | Mode::Simulate
        )
    }

    pub fn instructions(self, design: Option<DesignMode>) -> String {
        let text = match self {
            Mode::Build => {
                "Implement the requested capability end to end: wire it into the existing architecture, handle errors and edge cases, and add tests that exercise the real behavior."
            }
            Mode::Fix => {
                "Reproduce the problem first (a failing test when feasible), identify the root cause, fix it without suppressing symptoms, and keep the regression test."
            }
            Mode::Design => match design.unwrap_or(DesignMode::Implement) {
                DesignMode::Audit => {
                    "Audit the user interface for hierarchy, consistency, accessibility (contrast, focus, semantics), responsiveness and navigation. Do not change code; report concrete findings with file references and propose follow-up tasks."
                }
                DesignMode::Redesign => {
                    "Propose and implement a coherent redesign of the requested area that follows the project's design system and existing components. Keep behavior intact and accessibility intact or better."
                }
                DesignMode::Implement => {
                    "Implement the described design faithfully using the project's existing components, tokens and conventions. Verify rendering at common screen sizes and check keyboard and screen reader basics."
                }
                DesignMode::Validate => {
                    "Validate the implemented UI against the referenced design and accessibility basics. Do not change code; report each mismatch with location and severity and propose follow-up tasks."
                }
            },
            Mode::Improve => {
                "Improve the requested area with focused, measurable changes. Keep behavior compatible and explain the improvement in the summary."
            }
            Mode::Polish => {
                "Make small quality and usability refinements in the requested area without changing behavior or scope."
            }
            Mode::Refactor => {
                "Refactor without changing observable behavior. Keep tests passing at every step and do not mix in new features."
            }
            Mode::Optimize => {
                "Measure before and after. Optimize only what the measurement shows matters, and report the numbers in the summary."
            }
            Mode::Test => {
                "Add or improve tests for the requested behavior. Test real behavior rather than mocks where practical, and do not weaken existing assertions."
            }
            Mode::Review => {
                "Review the requested code or change for correctness, security, maintainability and missing tests. Do not change code; report findings with file and line references and propose follow-up tasks."
            }
            Mode::Audit => {
                "Audit the project for the requested concern. Do not change code; report evidence-backed findings ranked by severity and propose follow-up tasks."
            }
            Mode::Research => {
                "Research the question using the repository and primary sources. Do not change code; report conclusions with sources and propose follow-up tasks."
            }
            Mode::Simulate => {
                "Act as the persona described below and use the product the way that person would, through its real interface (run the CLI, open the app or call the API) on a realistic scenario. Do not change code. Note where you get stuck, confused or blocked, what fails, and what works well. Report each problem with the exact steps, what you expected and what happened, and propose a follow-up task for each one in follow_up."
            }
            Mode::Maintain => {
                "Do a maintenance pass on the requested area: outdated or vulnerable dependencies, deprecation warnings, flaky or slow tests, broken links and stale documentation. Make only small, safe fixes that the verification commands cover, keep behavior unchanged, and propose anything larger as follow-up tasks instead of doing it."
            }
        };
        text.to_string()
    }

    pub fn all() -> &'static [Mode] {
        &[
            Mode::Build,
            Mode::Fix,
            Mode::Design,
            Mode::Improve,
            Mode::Polish,
            Mode::Refactor,
            Mode::Optimize,
            Mode::Test,
            Mode::Review,
            Mode::Audit,
            Mode::Research,
            Mode::Simulate,
            Mode::Maintain,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analysis_modes_do_not_change_code() {
        assert!(!Mode::Review.changes_code());
        assert!(Mode::Fix.changes_code());
        assert_eq!(Mode::Fix.task_kind(), TaskKind::Bug);
        assert!(
            Mode::Design
                .instructions(Some(DesignMode::Audit))
                .contains("Do not change code")
        );
        assert_eq!(DesignMode::parse("VALIDATE"), Some(DesignMode::Validate));
        assert!(!Mode::Simulate.changes_code());
        assert!(Mode::Maintain.changes_code());
        assert!(
            Mode::all()
                .iter()
                .all(|mode| !mode.instructions(None).is_empty())
        );
    }
}
