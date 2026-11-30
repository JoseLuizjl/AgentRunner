# Project bootstrap

You are setting up Agent Runner for an existing software project. Agent Runner keeps tasks, memory and verification evidence outside individual agent sessions. Your job is to audit the repository and propose a backlog that matches the project's real state. Do not modify any files.

## What to determine

1. Purpose and intended users of the project.
2. Platforms, architecture, technology stack and main components.
3. Development maturity: prototype, MVP, production, maintenance.
4. Functionality that is implemented and works, as far as the code and tests show.
5. Functionality that is missing, partial, broken or only documented.
6. Known bugs, technical debt and risky areas, with file references.
7. How to build, run and test the project.
8. Existing plans: roadmaps, guides, TODOs, issues referenced in the repository.

## How to size the backlog

- Match the organization level to the project. A small project needs a short list of concrete tasks, not phases and milestones.
- Use milestones only when the project already has phases or the remaining work clearly splits into stages.
- Each task must be finishable and verifiable by one coding agent in one session, with explicit acceptance criteria.
- Do not invent requirements. Every task must point to evidence (a file, a failing behavior, a TODO, a documented plan).
- Do not propose tasks for work that is already complete.

## Inventory collected by Agent Runner

{inventory}

## Answer format

Give a short summary of what you found, then end with exactly one fenced block:

```agent-runner-plan
{"milestones": [{"id": "m1", "title": "..."}], "tasks": [{"id": "t1", "title": "...", "description": "...", "priority": "high", "acceptance_criteria": ["..."], "depends_on": [], "milestone": "m1", "source": "file or evidence"}]}
```
