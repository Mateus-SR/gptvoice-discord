# GPTVoice

## Talk with ChatGPT Voice in Discord

GPTVoice is a small native Windows app that brings a ChatGPT Voice conversation
into a Discord voice channel, so you and your friends can talk with ChatGPT
together.

It uses the normal ChatGPT website and your own ChatGPT account. You do not
need an OpenAI API key or a Realtime API subscription.

Each Discord server gets its own persistent ChatGPT browser profile. You can
use the same ChatGPT account in every server or sign into a different account
per server. The configured guild uses the main profile directory; additional
guilds receive isolated subprofiles automatically.

## What you need

- Windows 10 or newer with WebView2 installed (it is already present on most
  Windows systems).
- A Discord bot token.
- A ChatGPT account with Voice available.
- Brave, Chrome, or Edge installed for the dedicated ChatGPT browser session.
- A Discord bot invitation created with the `bot` and `applications.commands`
  OAuth2 scopes. Give the bot these permissions: **View Channels**, **Send
  Messages**, **Embed Links**, **Read Message History**, **Connect**, and
  **Speak**. Administrator permission is not required.

## First-time setup

1. Download the latest `GPTVoice_<version>_x64-setup.exe` from Releases and
   install it.
2. Open GPTVoice and select the **Config** tab.
3. If you do not already have a Discord bot token, open the [Discord Developer
   Portal](https://discord.com/developers/applications), choose **New
   Application**, name it, and create it. Open the app's **Bot** page in the
   left sidebar. Under **Build-a-Bot**, choose **Reset Token**, confirm, and
   copy the new token immediately. Discord only shows a token when it is
   generated, and resetting it invalidates the previous token. Treat it like a
   password and never share it.
4. Invite the bot to your server. In the Developer Portal, open **OAuth2** →
   **URL Generator**, select the `bot` and `applications.commands` scopes,
   select **View Channels**, **Send Messages**, **Embed Links**, **Read Message
   History**, **Connect**, and **Speak** under Bot Permissions, then open the
   generated URL and authorize the bot for your server.
   Members who use `/join` also need **Use Application Commands** allowed in
   that text channel.
5. In GPTVoice, open **Config** and paste the bot token. To find the Discord
   server ID, open **User Settings** (the gear beside your username), scroll
   the settings list until you reach **Developer**, open it, and turn on
   **Developer Mode**. Then right-click the server name or icon and choose
   **Copy Server ID**. Paste that value into GPTVoice and choose **Save
   changes**. A saved token is shown only as stars. GPTVoice starts the Discord
   connection automatically. The guild ID selects the server used for startup
   status and thread prefetching; other servers can still use the global slash
   commands.
6. Join a Discord voice channel and run `/join` in a text channel where the
   bot can send messages.
7. On the first run, GPTVoice opens its dedicated browser profile. Sign into
   ChatGPT and complete any human verification yourself. Then run `/join`
   again.
8. GPTVoice prefetches the five most recent ChatGPT threads automatically when
   the dedicated browser session starts. In the desktop **Status** tab, choose
   **New thread + Voice** or select a recent thread and choose **Resume + Voice**.

After Voice starts, the Status tab shows the active Voice, Intelligence, and
Language values prefetched from ChatGPT. If ChatGPT reports that microphone
access must be enabled in Settings, choose **Show browser**, grant the
permission, then choose **Reconnect Voice**. Reconnect refreshes the ChatGPT
page before starting Voice again.

Some free ChatGPT accounts do not expose an **Intelligence** setting in Voice.
GPTVoice treats that setting as unavailable and still discovers and controls
the available Voice and Language options.

GPTVoice can hide the dedicated browser after login. Use **Show browser** in
the desktop Status tab whenever you need to inspect it. The bot owner does not
need to remain in the Discord voice channel after the bot has joined.

## Desktop panel

GPTVoice opens a native desktop control panel with:

- Console logs with search, copy, and auto-scroll.
- Discord, browser, Voice, thread, and media status.
- Discord starts automatically when GPTVoice launches and stops cleanly when the
  desktop window closes.
- Audio and performance information.
- System and browser-profile information.
- Appearance, audio, browser, and masked-token configuration. Audio and browser
  settings are saved automatically when changed; volume changes also apply to
  an active relay immediately.

Closing the GPTVoice window stops GPTVoice and its dedicated browser sessions.
It does not close the user's normal Brave, Chrome, or Edge windows.

## Speaker names (original audio + local voice label)

This optional Windows mode uses the **same browser virtual microphone and
48 kHz stereo PCM relay as Continuous voice (original)**. GPTVoice identifies
the Discord participant from the voice protocol, synthesizes a short spoken
username announcement with local Windows desktop text-to-speech, and streams
the participant's **original voice** immediately after the announcement.
No Whisper server, API key, external TTS service, or ChatGPT text composer is
needed. ChatGPT's spoken responses still play in Discord.

1. Inform all participants that their username and original voice will be
   shared with ChatGPT, and get their consent.
2. Select **Settings > Discord input > Input mode > Speaker names
   (original audio + local voice label)**.
3. Leave and rejoin Discord voice with `/leave` and `/join`. Start or resume
   ChatGPT Voice normally, with the ChatGPT microphone live.
4. Take turns speaking and use the Console's `Speaker audio (5s)` statistics
   to confirm names are cached, prefixes emitted and original PCM forwarded.

The mode prefers an installed Portuguese desktop speech voice (Brazilian
Portuguese first), otherwise uses the installed default Windows voice. If
the Windows speech engine is unavailable, the join reports an error rather
than sending unlabelled speech. There is a short initial synthesis delay for
each new speaker, after which the name audio is cached in memory. Simultaneous
speakers are serialized, and bounded queues may drop very late audio rather
than replay a backlog. Exact written labels and name pronunciation are not
guaranteed because ChatGPT still performs the final transcription. The
continuous mode remains available unchanged.

## Speaker names (local Whisper)

The default **Continuous voice (original)** mode is unchanged. The optional
**Speaker names (local Whisper)** mode keeps Discord speakers separate using
their Discord user IDs, transcribes their individual speech locally, and sends
messages such as `hiroshi: Olá!` through the integrated ChatGPT Voice composer.
It uses the unique Discord username for the label, so matching display names
do not cause confusion. ChatGPT's spoken replies still play in Discord.

### Windows setup (no API key)

1. Download a Windows binary (CPU or a compatible GPU version) from
   [whisper.cpp Releases](https://github.com/ggml-org/whisper.cpp/releases).
   Extract it, keeping its DLLs together with `whisper-server.exe`.
2. Download the multilingual
   [ggml-base.bin model](https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin)
   into that directory. Use `ggml-small.bin` instead for a more capable but
   slower model. Do not use an English-only `.en` model for Portuguese.
3. Open PowerShell in the directory containing the executable and run:

   ```powershell
   .\whisper-server.exe -m .\ggml-base.bin --host 127.0.0.1 --port 8178
   ```

   Keep the terminal open while using GPTVoice. Do not expose the server to
   other computers or run it as administrator. It listens only on localhost.
4. In GPTVoice, choose **Settings > Discord input > Input mode > Speaker names
   (local Whisper)**. Set **Whisper language** to `pt` for Portuguese or `auto`
   for automatic language detection. Changes apply on the next voice join.
5. Inform everyone in the channel that their Discord username and
   transcribed speech will be sent to ChatGPT; obtain their permission.
   Run `/leave` if already connected, then `/join`.
6. Start or resume integrated Voice from the desktop Status panel. Keep the
   ChatGPT microphone unmuted and the normal message composer empty. If the
   browser reports a missing composer, show the browser and check that Voice
   is active in the integrated chat interface.

Whisper is local and does not require a paid API. ChatGPT account limits still
apply. The installer does not bundle the Whisper model or executable.

Speech is buffered until roughly 700 ms of silence, or a maximum of 12 seconds,
then transcribed. Simultaneous speakers have independent buffers. The queue
is bounded and processes finished utterances in order; slow hardware may
increase latency or cause utterances to be skipped. Very quiet, very short
speech or audio without a verified Discord user mapping can be missed.
This mode sends text, so tone and other vocal cues are lost. It depends on
ChatGPT's web composer and may need updating if the website changes. If a
manual draft is present or the send control cannot be found, the relay does
not overwrite it or retry a potentially successful submission. Check the
browser and runtime logs if speech is missing.

## Discord member panel

After a successful `/join`, GPTVoice posts one shared panel in the server. The
panel is intentionally small so members do not need access to the desktop app:

- **Join voice** and **Leave voice** control this server's Discord voice relay.
- **Mute input** and **Unmute input** control the ChatGPT microphone stream.
- **Reconnect** refreshes the ChatGPT Voice connection for the active thread.
- The panel shows the active thread, current Voice, Intelligence, and Language.

Button presses edit the same message instead of posting a new message each
time. GPTVoice removes the tracked panel when the app shuts down normally.
The local desktop panel remains the administrator's place for ChatGPT threads,
Voice settings, browser visibility, and configuration.

## Audio and privacy

GPTVoice is a local, user-operated relay. It does not send voice data to a
GPTVoice server or store a central copy. When a guild session is active,
Discord voice audio is received by the local app. In the default mode it is
mixed into one ChatGPT microphone stream and sent to ChatGPT/OpenAI through
the signed-in ChatGPT web session. Speaker names mode uses local transcription
as described above.

GPTVoice does not currently include an in-app consent-management system. The
person operating GPTVoice must inform everyone in the voice channel, before
enabling the relay, that their voice may be sent to ChatGPT/OpenAI. They are
responsible for obtaining any permission required by applicable law, Discord
rules, or server rules.

Do not use GPTVoice to relay audio from people who have not been informed.
Participants who do not want to take part should leave or mute the voice
channel, or ask the operator to stop the relay.

In continuous voice mode, participating voices are mixed into one shared
conversation. In spoken speaker-names mode, locally synthesized usernames
and the participants' original audio are forwarded to ChatGPT using the
original virtual microphone; the audio and name clips are buffered in memory.
In experimental Whisper speaker-names mode, GPTVoice sends individual audio segments
to the locally running whisper.cpp server (127.0.0.1), resolves the Discord
username, and submits the name and transcription to ChatGPT. It does not also
send those raw voice segments to the ChatGPT microphone. GPTVoice keeps
temporary audio buffers and WAV data in memory and does not intentionally
save voice recordings. The local Whisper server may print transcription text
in its own terminal, depending on its settings.

OpenAI's processing is governed by the signed-in ChatGPT account and OpenAI's
policies. GPTVoice cannot control OpenAI's retention, training, or regional
processing. This section is a technical disclosure, not legal advice.

GPTVoice stores its settings here:

```text
%LOCALAPPDATA%\GPTVoice\config.json
```

The file contains the Discord bot token. The dedicated browser profiles under
the same folder contain browser login data. Protect both locations like a
password and never upload them.

## Slash commands

- `/join` - join the current voice channel and start the guild relay.
- `/leave` - leave the voice channel and stop the guild session.
- `/status` - show whether the Discord gateway is connected.

`/join` creates the public member panel after the relay connects. Members can
then use its voice, input-mute, and reconnect controls. ChatGPT threads, Voice
settings, browser visibility, and administrator configuration remain managed
from the local desktop Status and Config tabs.

## For developers

Building the Windows app requires a current Rust toolchain, the Tauri CLI,
WebView2, and the Windows C++ build tools. The packaged app does not require a
Node.js runtime, Playwright download, or extra Windows audio driver.

```powershell
cargo test --manifest-path src-tauri/Cargo.toml
cargo tauri dev
cargo tauri build
```

If Node.js is available, `npm test` runs the small browser-asset check as well.

The current app is organized as:

```text
src-tauri/            Rust/Tauri desktop host, browser relay, and Discord runtime
tauri-ui/             Native control panel frontend
src/browser/          Browser-injected media bridge asset used by the Rust host
test/                 Browser-asset checks; native tests live with the Rust code
src-tauri/icons/      Windows application icons
```

The release installer is produced in `src-tauri/target/release/bundle/nsis/`.

### GitHub Actions builds

The **Windows build** workflow runs on pushes to `main` and `feature/**`,
pull requests to `main`, and manual runs. Open the repository's **Actions**
tab, choose **Windows build**, then **Run workflow** (select the desired
branch). Once the workflow passes, open the completed run and download the
**GPTVoice-Windows-x64** artifact, extract it, and install the NSIS setup
executable. The artifact expires after 14 days. No Discord token or ChatGPT
credentials are required by the build.

## License

GPTVoice is released under the MIT License. See [LICENSE](LICENSE).

The MIT License allows people to use, modify, and redistribute GPTVoice as
long as they keep the copyright and license notice.

## Trademarks

GPTVoice is an independent hobby project. It is not affiliated with or
endorsed by OpenAI, ChatGPT, Discord, Brave, Chrome, or Edge.
