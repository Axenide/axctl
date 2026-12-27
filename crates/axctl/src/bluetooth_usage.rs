pub const BLUETOOTH_USAGE: &str = r##"Usage: axctl bluetooth <action> [args]

  status                  Show Bluetooth backend and adapters
  capabilities            Show Bluetooth backend capabilities
  adapters                List Bluetooth adapters
  adapter-set [--adapter ID] [--alias NAME] [--powered|--unpowered] [--discoverable|--no-discoverable] [--pairable|--no-pairable] [--connectable|--no-connectable] [--discoverable-timeout SEC] [--pairable-timeout SEC]
                          Set adapter properties
  power on|off [--adapter ID]
                          Power an adapter on or off
  discoverable on|off [--adapter ID]
                          Set adapter discoverable on or off
  pairable on|off [--adapter ID]
                          Set adapter pairable on or off
  scan [--adapter ID] [--duration SEC] [--transport auto|bredr|le] [--uuid UUID ...]
                          Scan for devices
  discovery-start [--adapter ID] [--transport auto|bredr|le] [--uuid UUID ...]
                          Start discovery
  discovery-stop [--adapter ID]
                          Stop discovery
  discovery-filters [--adapter ID]
                          List supported discovery filters
  devices [--adapter ID]  List devices (all adapters if ID omitted)
  device <ADDRESS> [--adapter ID]
                          Get one device
  pair <ADDRESS> [--adapter ID]
                          Pair with a device (interactive)
  cancel-pairing <ADDRESS> [--adapter ID]
                          Cancel pairing
  connect <ADDRESS> [--adapter ID]
                          Connect a device
  disconnect <ADDRESS> [--adapter ID]
                          Disconnect a device
  connect-profile <ADDRESS> <UUID> [--adapter ID]
                          Connect a profile
  disconnect-profile <ADDRESS> <UUID> [--adapter ID]
                          Disconnect a profile
  remove <ADDRESS> [--adapter ID]
                          Remove a device (alias: unpair)
  trust <ADDRESS> on|off [--adapter ID]
                          Trust or untrust a device
  block <ADDRESS> on|off [--adapter ID]
                          Block or unblock a device
  alias <ADDRESS> <NAME> [--adapter ID]
                          Set a device alias
  pairing-pending         List pending pairing prompts
  pairing-reply <ID> [--pin PIN|--passkey N|--accept|--reject]
                          Reply to a pairing prompt
  pairing-cancel <ID>     Cancel a pairing prompt
  help                    Show this help
"##;
