The plan is settled: {{plan_path}}{{plan_note}}. Now implement it, across every repository it
names. Never pause for the user: decide from the code, the plan and sensible defaults.

{{workers}}
Run each repository's required tests, lints and type checks before review. Fix regressions
from this work. {{gate_job}}
{{gate_rule}}
{{baseline}}
{{commit_rule}}

End your final message with one fenced block, info string `twr-implement`, and nothing after
it: whether the plan is implemented (`done`, or `partial`) and the gates you ran, like this
(without the indentation):

    ```twr-implement
    {"status": "done", "gates": {"ran": ["cargo test --workspace"], "result": "pass"}}
    ```

The review starts only from `done` and green gates. The hub reads only that block of your final
message.
