# Release notes

English counterpart of `CHANGELOG.md`, shown in the English interface: same versions, same number of items, same order (`cargo test` checks this).

## 0.5.22 · Unreleased
- New: RedNote albums: choose Download on a creator's album to save every note's text and its original images without watermarks
- New: Database backup: a compressed copy every week in the folder you choose, 1 to 8 copies kept, restore any time (Settings → Devices & backup; off by default)
- New: “Media and files” in chats and Bot: browse videos, images, audio and files, and jump back to the message each came from
- Improved: A new look: chats and projects sit in the left column, each screen does one thing, in light and dark
- Improved: Chats sit folded under their project in the left column; open one project at a time. Each chat shows the logo of its AI
- Improved: Sources, Team and Settings stay at the foot of the left column; Sources is its own page with switches, counts and the last 14 days
- Improved: Now shows only chats to resume, what waits for you, group chats and recent pieces
- Improved: An AI's steps, the pieces it hands back and the terminal open beside the chat; click again to close
- Improved: The board has Blocked, Doing and To do; empty columns take no space, and Chats and Done have their own pages
- Improved: Drag the window by its top bar, sidebar, buttons or any empty space
- Improved: Scheduled tasks, runs, items that need you and memories to confirm start folded; open one to see more
- Improved: What an AI hands back counts as done; send it back if it is wrong
- Improved: Search goes straight to any source and any setting
- Improved: A source opens as one column of text, with a contents menu for long articles
- Improved: Pieces, weekly reports and drafts are one column too; sources, contents and past versions open on the right
- New: Quote a piece in a chat: it opens the project’s latest chat and writes the piece into the input
- Improved: The mini window is one list; opening an item returns to the full window
- Improved: RedNote images are saved as originals without watermarks
- Improved: Much lower background CPU use and disk activity (WeChat chats, follows, shared sources)
- Improved: Reading WeChat on this computer now uses a pasted key
- Improved: Things, Usage and Group shares open at once with what is already there
- Improved: Downloads, Captured, Mail brief and Projects show more rows per screen
- Improved: Captured shows when an item was saved; hover to see when it was published
- Improved: Forwarded chats open at the latest forwarded message
- Improved: The automatic task mode "Notify only" is now "Ask first"
- Improved: Switches for automatic tasks are all under Schedules in Bot; project setup holds only that project's own settings
- Improved: Lower CPU use while the window is idle
- Improved: Settings are six groups, with sources under Capture; one click opens the exact setting
- Improved: Layout of team Projects, company space and enterprise management
- Improved: Experience checks show the old and new conclusion side by side; "Keep the old one" is remembered and can be undone
- Improved: Usage lists one subscription quota per row for easy comparison
- Improved: Errors appear in the current language only, and failed downloads say why
- Improved: Work briefs you send out follow the interface language
- Improved: Project rules and long-term memory are split into active, pending and disabled, with one-click adopt and undo
- Improved: Briefs, experience, things and assessments inside a piece open with one click
- Improved: "Send to Bot" on a source brings the content along; you write what to do with it
- Improved: All menus share one style, with Delete in red at the end
- Improved: A live session's summary is one report that follows light and dark mode and reads well on a phone
- Improved: Layout of live recaps, WeChat chats, storyboards and workflows
- Improved: The industry workspace has a flat layout and follows light and dark
- Improved: Tabs, filters, switches and dialogs share one style
- Improved: Long lists can be searched and long text can be edited on several lines
- Improved: Errors appear in English in the English interface
- Improved: Settings named in error messages match the current settings
- Improved: Failed actions say why, in red
- Improved: When something cannot be loaded, the reason and a Retry appear instead of "nothing yet", and content already shown stays
- Improved: Dates are written one way, and finished items show the day they were done
- Improved: The English interface no longer translates your project, group and file names
- Improved: When an automatic task stops (mail, device sync, Feishu, folders, pushes and more), the capture status in the left column says why
- Improved: Long links in original mails are shortened to an arrow
- Improved: New-message notices no longer cover buttons
- Improved: Lists without matches offer to clear the filter
- Improved: Text is no longer cut off in the English interface and in small windows; release notes are available in English
- Improved: Interface wording and error messages are consistent and formal
- Improved: Text and buttons use one typeface
- Improved: Lists, links and checkboxes line up with the heading above them
- Improved: Projects, Knowledge, group Q&A, deliverables and other long lists open faster
- Improved: The first start after an update is faster
- Improved: Searching response content on the Endpoints page shows matches as they are found
- Improved: Search is faster (Ctrl K and Captured)
- Improved: Pieces, long articles, posts with many comments and very large responses open faster
- Improved: Exporting dozens of pieces at once no longer freezes the page
- Improved: With "Last 2,000" or "All" selected, new WeChat messages are added at the end, and the view stays put while you read earlier ones
- Improved: WeChat chats open faster and show more messages per screen
- Improved: Emoji codes in comments, search results and quotes appear as emoji
- Improved: The all-platform table in Captured keeps only the columns every platform shares
- Improved: Clearing raw records backs up only those records instead of copying the whole database
- Improved: Search uses an index: results update as you type and stay fast as your data grows
- Improved: Faster search in raw records
- Improved: An alert when Channels capture stops, and built-in plugins update with the app
- Improved: A replaced experience entry opens the one that replaced it
- Improved: The Bot gets things done faster
- Improved: The old version of Pi is deleted after an upgrade and no longer takes up space
- Fixed: Posts with comments opened without their text
- Fixed: The Bot's reply sometimes showed only its last sentence
- Fixed: A question from the Bot was sometimes missing
- Fixed: Task records stayed at "Running" after the page was reloaded
- Fixed: Chinese measure words left in the English interface
- Fixed: The user group entry in Settings could not be clicked
- Fixed: Team access requests opened a blank page
- Fixed: Sharing scope still said "cannot connect" after the network came back
- Fixed: Team project progress bars did not match the number of items
- Fixed: Knowledge topics and publish tracking stayed at "Loading" when opened again
- Fixed: Two sample demos stopped halfway, and real content showed up in demos
- Fixed: A drawer covered the target button after choosing "Go" in Getting started
- Fixed: Live replay statistics only covered the first 10 minutes
- Fixed: Automatic tasks stopped by an error were shown as done
- Fixed: "Running" next to a chat title referred to another chat
- Fixed: Going back to Mail showed "No mail briefs yet" by mistake
- Fixed: "Version history" on a published piece did nothing
- Fixed: Tables with a long first column squeezed the other columns into vertical text
- Fixed: A string of digits appeared in one-to-one WeChat chats
- Fixed: The ⋯ menu did not open in mini-window chats
- Fixed: Narrow windows cut off titles and hid the last table column
- Fixed: New WeChat messages sometimes took more than ten seconds to appear
- Fixed: "Group today" missed messages received shortly before it ran, and "@you" showed old content
- Fixed: "Save" did nothing in the enterprise single sign-on settings
- Fixed: "Useful / Not useful" on a knowledge answer returned an error
- Fixed: Clear, uninstall and remove reported success even when they failed
- Fixed: Expanded content closed by itself during background refresh
- Fixed: Dialogs opened in the middle instead of at the top
- Fixed: Tabs in Project setup and other dialogs were squeezed and cut off
- Fixed: Number cards and charts in pieces left out some content
- Fixed: "Copy" did nothing in a scheduled task's report
- Fixed: Lists were incomplete when choosing chats to follow, linking group chats or picking a draft
- Fixed: "Marked done by AI" appeared repeatedly on an item
- Fixed: Gmail stopped syncing after a dropped connection
- Fixed: Device sync kept failing once the synced content passed 1 MB
- Fixed: Notifications were lost while the phone was offline
- Fixed: Messages sent from the phone sometimes never reached the chat
- Fixed: The phone missed content while Antigravity or Pi wrote a long reply
- Fixed: No phone notification when Pi was waiting for approval
- Fixed: The video download component could not update
- Fixed: No notice when an article forwarded to File Transfer could not be saved
- Fixed: The last categories in Settings were out of reach in the smallest window
- Fixed: The last column was missing when comparing workflow plans
- Fixed: WeChat messages sent in the same second appeared in the wrong order
- Fixed: Some WeChat chats were missing a stretch of older messages
- Fixed: WeChat voice messages in the new format could not be played or transcribed
- Fixed: WeChat announcements, notes, calls, locations, contact cards, transfers and Channels live shares showed no content
- Fixed: In narrow windows, WeChat chats had no filters, search or summary
- Fixed: Filtering a WeChat chat without matches left the page blank
- Fixed: Items without a project could not be opened
- Fixed: The Bot could not click buttons inside cards on web pages
- Fixed: Topic markers appeared in RedNote text
- Fixed: Raw records could not be cleared while new ones kept arriving
- Fixed: Searching for an English word also matched field names, IDs and layout code in the data
- Fixed: Chinese could not be typed in the search boxes for mail and Bot tasks
- Fixed: Search started before a pinyin word was chosen
- Fixed: For very large responses, the right side listed only the fields of the first 50 records
- Fixed: An endpoint was marked "Check mapping" by mistake after opening a few videos without comments
- Fixed: Background tasks, usage details, skill categories and project reports stayed in Chinese in the English interface
- Fixed: Labels such as “Failed” and “Not connected” were gray; they are red now
- Fixed: The capture certificate stayed on the computer after Nuttle was uninstalled (Windows)
- Fixed: Channels videos were no longer captured after WeChat updated its player page
- Fixed: Download and Export did not save a file (Mac)
- Fixed: Empty dates looked like today (Mac)
- Fixed: With two copies of the browser extension, the update notice kept coming back
- Fixed: Find in conversation did not find messages
- Fixed: Channels videos without a title could not be downloaded
- Fixed: Some WeChat avatars were blank
- Fixed: Scrolling back in a running chat could lose your place
- Improved: To-do wrap-ups and scheduled tasks are one centered line in a chat; messages from other chats show who sent them instead of looking like yours

## 0.5.21 · 2026-12-02
- New: TunTunShu, the edition for mainland China, available at tuntunshu.cn and connected to servers in China
- New: Douyin live sessions: audio, live transcript, comments, gifts, arrivals and products, with a full summary when the stream ends
- New: The Bot browses, operates and downloads in your own Chrome, keeps a to-do list and continues after a restart
- New: Bot skills: install skills from GitHub or this computer inside a chat, and switch them by category
- New: The project page keeps folders, chats and knowledge at the top; choose the AI when starting a chat
- New: Guided start: see how it works with sample data, then build your own step by step
- New: WeCom replays that only have a playlist can be processed, with progress
- New: Works with the Nuttle extension installed from the Chrome Web Store
- Improved: Live session details load comments and arrivals by tab and only fetch new entries, so they no longer freeze
- Fixed: When the Bot fails it says why instead of showing a status code

## 0.5.19 · 2026-11-15
- Improved: WeChat on Mac: paste the master key; get it once with the key tool and paste it into Nuttle
- Fixed: Chats appear right after the key is pasted, without reopening the page; a wrong key is explained and the text stays for another try

## 0.5.18 · 2026-11-07
- Fixed: Chat history was not found when WeChat's storage had been moved (for example E:\Tencent\weixin): Nuttle now follows WeChat's own location, and you can choose the folder by hand
- New: Project chats can switch model and thinking level, and the AI sees what you write while it is working
- New: When a project chat waits for your approval, the computer notifies you and the first row on the home page opens it
- New: Handle pending cards and delete or rename chats on the phone; open requests survive an app restart
- Improved: Changes to project permissions apply to running chats at once; "Continue on computer" opens the terminal directly
- Improved: The browser extension and the website use the acorn icon

## 0.5.17 · 2026-11-06
- New: Phone app (iPhone): Settings → Phone → Pair a phone and scan the code; one computer can pair several phones
- New: Settings → Projects: after adding a project, start Claude Code / Codex chats on the phone, talk, approve, answer and stop; continue on the computer
- New: Team edition: team page, invitations in the app, assigning and accepting work, shared team material (end-to-end encrypted)
- New: Capability library and request assessments in a fixed format; the Bot supports /评估 and /案例
- Improved: Pending items are grouped by source, approval dialogs use side-by-side buttons, and texts are shorter everywhere
- Fixed: When the phone and computer versions do not match, both sides say which one to update

## 0.5.16 · 2026-11-04
- Fixed: With several WeChat accounts on one computer, the key was requested for the wrong account; accounts are now checked one by one
- Improved: My devices lists computers only, with three access levels and a separate switch for WeChat chats
- Improved: Pending items are grouped by source, with other computers in their own group; approval dialogs use side-by-side buttons

## 0.5.15 · 2026-11-04
- New: WeChat Channels live sessions: recording starts only when you choose it and can be paused; speech is transcribed live, with comments, viewer counts and featured products
- New: Live video can be recorded too and played in parts; while recording, video, transcript and comments follow the latest entry
- New: WeChat voice messages can be played and transcribed
- New: Device sync: computers signed in to the same account sync settings, saved items, knowledge plans and pieces, end-to-end encrypted, with one switch
- New: My devices: see whether your other computers are online and let them access each other (off by default for newly paired computers)
- New: Topics, projects and a group's day can be shared as links that update with the content, with optional comments
- New: The Nuttle Bot can look at images and videos
- New: Publish kits: video, cover and text laid out like the RedNote publish page, with title and body copied separately and daily numbers after publishing
- New: Briefs list what is rising in the period
- New: One-click comment expansion for Douyin and Instagram; TikTok expands second-level replies
- Improved: Cloud AIs are read-only by default, exclude WeChat chats, and each has its own key
- Improved: When a cloud AI or device sync keeps disconnecting, Nuttle suggests a direct connection for nuttle.dev
- Fixed: The WeChat program was not found when it was installed outside drive C
- Fixed: Numbers after publishing were not recorded when a platform sent them as text (for example RedNote likes)
- Fixed: Recorded live video was sometimes empty, and live session details did not open

## 0.5.14 · 2026-10-29
- New: Updates download in the background; install with "Restart to update" or at the next start
- New: Select all search results when choosing chats and people
- New: Followed chats can be checked every 1 or 3 minutes
- New: Douyin Jingxuan, Bilibili video pages and Amazon product pages are captured
- Improved: Sign-in is a single-column form, and the account page is centred
- Improved: Opening a chat shows its messages first
- Improved: Slows down when there are too many web connections, so the network stays usable
- Fixed: A stalled update download now resumes by itself
- Fixed: The computer lost its internet connection after Nuttle was force-closed
- Fixed: When the proxy fails, the network is restored first and the proxy reconnects afterwards

## 0.5.13 · 2026-10-29
- Improved: Wider settings page; sign in on the account page, which lists what works before and after signing in

## 0.5.12 · 2026-10-29
- New: Today, for followed chats: the topics discussed, their share of the day, and the original messages behind them
- New: Follow a member: what they said in a chat is listed separately with one-line topics, and small talk is folded
- New: Knowledge → Shares: links and files shared in followed chats are organised and can be added to topics
- New: Knowledge → Q&A: questions and answers from chats are paired and marked as solved or open
- New: Bot page: briefs, analyses and other scheduled results in one place
- New: Nuttle IDs: content, comments and messages have an ID your AI can use to read the original
- New: Your AI can read WeChat chats you have opened
- New: TikTok: capture of posts, search results and comments, and video download
- New: Local logs; feedback can include the computer's status for troubleshooting
- Improved: Calmer home page, sidebar, Knowledge, Data and Settings, with secondary actions under ⋯
- Improved: Knowledge plans show one per row; click for details
- Improved: When WeChat cannot be read on this computer, the home page says so
- Fixed: Enabling a platform while its site was already open captured nothing
- Fixed: Jumping from a quote back to the chat did not stop at the message
- Fixed: Full Disk Access stopped working after a Mac update

## 0.5.11 · 2026-10-28
- Fixed: False warning "the browser extension is not injected into any platform" after an update

## 0.5.10 · 2026-10-28
- Fixed: The browser extension re-injected every open page when a page was opened or platforms changed, which caused stutter and higher memory use
- Improved: The floating Nuttle button only appears on RedNote, where it has functions
- Improved: Pasting a Douyin link downloads the video you have already viewed

## 0.5.9 · 2026-10-28
- New: Analyses can use "Common questions", which merges questions asked repeatedly in chats with their answers
- New: Video download: from YouTube details, or by pasting a link on the Downloads page (install the video component in Settings)
- New: WeChat picture articles show all images and live photos
- Improved: The app is named 囤囤鼠 on Chinese systems
- Improved: New installs follow the system language
- Improved: Getting the WeChat key again finishes at once
- Improved: Faster jump from an analysis quote back to the WeChat chat
- Fixed: The ⋯ menu at the bottom right of an analysis result did not show
- Fixed: Comments were lost on WeChat articles with many comments

## 0.5.8 · 2026-10-27
- New: Pushes support Bark and ntfy phone notifications and Feishu group bots
- New: Pushes can include every newly captured item
- Fixed: The Mac version was reported as damaged after downloading it in a browser

## 0.5.7 · 2026-10-27
- New: Mac version (Apple silicon)
- New: Analyses can run weekly, cover only new content and appear in the brief
- New: The same content in several chats or platforms counts once, with "Also seen in" in its details
- New: Your AI can search all data at once
- New: The full export includes items and projects
- New: Failed reads say why, and the home page reminds you when a platform has had nothing new for days
- New: The platform card shows when WeChat Channels cannot be recognised
- New: Settings show a dot when a new version is available
- Improved: Larger text, higher contrast and line icons in the sidebar; Windows 11 uses the system material
- Fixed: Channels videos were not recognised after an update of the official plugin

## 0.5.6 · 2026-10-26
- New: Scan a code in Settings to join the user group
- New: For sites Nuttle does not support yet, your AI can connect them by following the connection guide
- New: Anonymous usage statistics that only count how often features are used; can be turned off in Settings
- Improved: "Advanced" in Settings is now "Developer"

## 0.5.5 · 2026-10-26
- New: WeChat favourites show covers, and images viewed in WeChat on this computer open directly
- Improved: WeChat favourites are read as soon as the switch is on and updated at every start
- Improved: "Import favourites" on the platform card is now "View favourites"
- Improved: Every item on the Data page opens its details
- Improved: WeChat favourites show the sender's remark or nickname
- Fixed: Videos in WeChat favourites were labelled as voice and other wrong types

## 0.5.4 · 2026-10-26
- New: Closing the window keeps Nuttle in the tray and capture running; quit from the tray menu
- Improved: Settings show one group at a time
- Improved: "Platforms" in the sidebar returns to the platform list
- Improved: Platform cards keep only install and on/off; tasks for your AI moved to Settings → Connect your AI
- Improved: Interface texts use written language
- Fixed: Plugins such as WeChat Channels could not be installed or updated
- Fixed: An uninstalled RedNote plugin appeared under Advanced

## 0.5.3 · 2026-10-26
- Fixed: Very old content shows its date instead of "thousands of days ago"
- Fixed: Text overlapped in the English sign-in box

## 0.5.2 · 2026-10-26
- New: Accounts: features that produce results need a sign-in and are free for a limited time
- New: Select content on the Data page and choose "Analyse these"
- Improved: Insights moved into Knowledge as Briefs
- Improved: Only "Your call" remains; no more accepting or rejecting one by one
- Improved: Knowledge updates check existing plans first and merge duplicates
- Improved: Items from group chats only include what concerns you
- Improved: RedNote and WeChat chats are separate sources on the Data page
- Improved: The browser extension updates together with the app
- Fixed: RedNote covers broke after a few days
- Fixed: Recently captured did not show content that was seen again

## 0.5.1 · 2026-10-25
- Fixed: "Full window" in the mini window opened a chat by mistake
- Improved: New-content notices moved to the bottom right

## 0.5.0 · 2026-10-25
- New: Projects: group chats become requests, to-dos and blockers
- New: AI follow-up, with a switch for each chat
- New: Weekly project reports and client delivery reports
- New: My weekly report, stage recaps and a request backlog
- New: Create articles, scripts and storyboards from the Knowledge page
- New: Home reminders for overdue items and report drafts
- New: Push to Feishu groups
- Improved: Settings are grouped, and release notes open in a dialog
- Improved: One-line page headings keep the focus on content
- Fixed: Accidental clicks when switching from the mini window to the full window

## 0.4.0 · 2026-10-23
- New: Kuaishou, YouTube, Instagram and Feishu group chats
- New: Reads WeChat chats, images and videos
- New: Insights use your own model
- New: Daily, weekly and monthly digests
- New: Knowledge categories
- New: Pushes to WeCom, DingTalk and Feishu
- New: Export of all data
- Improved: One card per platform on the Platforms page
- Improved: New-content notices on the home page
- Fixed: Several issues
