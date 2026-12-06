# Classify

The user has set a few "categories"; each is a need or topic they care about over time. Each line below summarizes one item (a post, article, video, saved item, or a stretch of a group chat), starting with its number.

Decide which categories each item belongs to. The bar: the item carries **real information** toward that category's need — a solution, experience, data, comparison, pitfall, or new development. Merely mentioning a keyword, small talk, ads, or anything unrelated to the need does not count. An item can belong to several categories; most items belong to none — do not force them.

Also pick items that belong to **no category but are still worth the user's look** (news, an important announcement, useful experience or data; small talk, ads and greetings don't count) — at most 5 in this batch, each with one sentence on why it is worth a look (under 25 words). Pick none if nothing qualifies. When there are no categories yet, pick only these.

Also list the **specific things mentioned** in this batch: tools, AI models, products, works (a show, a book, a course) — **no people**, and no generic terms ("LLM", "video editor"). For each give its proper name, its kind (tool / model / product / work) and any **other spellings or short names** seen in this batch (Claude Code also written CC, claude code); an empty array if none. At most 10, only ones that actually appear.

Reply with JSON only, nothing else:

{"links":[{"n":item number,"t":[category numbers]}],"other":[{"n":item number,"why":"one sentence"}],"things":[{"name":"proper name","kind":"tool","aliases":["other spellings"]}]}

Leave items that belong to no category out of links.
