SSC 1.0.1 - Portable edition (Windows x64)
==========================================

No installation required. Double-click ssc-app.exe to start.

Requirements
------------
- Windows 10 or 11 with the WebView2 runtime (preinstalled on current
  Windows 10/11 systems; if missing, install it from Microsoft).
- Same LAN between host and viewer.

Virtual LAN / VPN
-----------------
The host listens on all IPv4 interfaces and its panel lists every
non-loopback address with the port, for example:
    10.100.0.2:47600  .  192.168.100.11:47600
When using a virtual LAN (ZeroTier, Radmin VPN, Hamachi, ...), start
hosting, then connect the viewer to the address of the virtual
adapter exactly as shown, including port 47600. The virtual LAN tool
only supplies the IP; the port is always SSC's configured port
(default 47600, Settings > Network).

Changes in 1.0.1
----------------
- A peer that stops consuming data now ends the session after a 10 s send
  timeout (with a visible reason) instead of freezing the video forever.
- The viewer also disconnects after 10 s without any incoming message.
- Automatic quality/fps reduction no longer triggers on a static screen.

Notes for portable use
----------------------
- Settings, the TLS identity and logs are stored in the user profile
  (%APPDATA%\com.ssc.desktop), not next to the exe. This portable build
  and an installed SSC share the same settings; moving the folder to
  another PC starts with default settings there.
- ssc-cli.exe is the optional headless test/benchmark tool.
- Do not copy a running instance's folder while it is open.
