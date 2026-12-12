{{review_mode}}

Run the repository's tests, lints and type checks. Distinguish regressions from pre-existing
failures. Leave unrelated failures alone and report them, including any checks you could
not run. {{gate_job}}

Write one GOAL paragraph for the reviewer describing the intended behavior, what is out
of scope and any failing or blocked checks. Include the commands and their results.

The review covers {{scope}}:
{{repos}}

End your final message with the GOAL paragraph in a fenced block of its own, info string
`twr-goal`, and nothing after it, like this (without the indentation):

    ```twr-goal
    <one paragraph>
    ```

The hub reads only that block of your final message. The loop's files are in {{folder}}.
