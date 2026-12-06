# Suggest categories

Below is what the user recently read and what was said in their group chats (one item per line). Find the **needs or topics they keep coming back to** and suggest 5–8 categories.

For each category:
- name: at most 4 words, like "Local LLM deployment"
- need: one sentence on what they want to solve, like "run an LLM good enough for coding on a single 24 GB GPU"
- keywords: 2–5 clue words

Only suggest ones backed by a fair amount of content; skip ones that are too broad (like "AI" or "life") or appear only once. Do not repeat existing categories.

Reply with JSON only, nothing else:

{"topics":[{"name":"…","need":"…","keywords":["…"]}]}
