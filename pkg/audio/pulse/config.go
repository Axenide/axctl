// Adapted from github.com/gen2brain/pulse v0.1.0 (MIT). See LICENSE in this directory.
package pulse

import (
	"bufio"
	"net"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

const (
	cookieSize  = 256
	defaultPort = "4713"
)

type address struct {
	network, addr string
}

type clientConf struct {
	defaultServer string
	defaultSink   string
	defaultSource string
	cookieFile    string
}

func homeDir() string {
	if h := os.Getenv("HOME"); h != "" {
		return h
	}

	h, _ := os.UserHomeDir()

	return h
}

func configFile() string {
	if f := os.Getenv("PULSE_CLIENTCONFIG"); f != "" {
		return f
	}

	var local []string

	if p := os.Getenv("PULSE_CONFIG_PATH"); p != "" {
		local = append(local, filepath.Join(p, "client.conf"))
	} else if h := homeDir(); h != "" {
		local = append(local, filepath.Join(h, ".pulse", "client.conf"))

		if x := os.Getenv("XDG_CONFIG_HOME"); x != "" {
			local = append(local, filepath.Join(x, "pulse", "client.conf"))
		}

		local = append(local, filepath.Join(h, ".config", "pulse", "client.conf"))
	}

	for _, f := range append(local, "/etc/pulse/client.conf") {
		if fi, err := os.Stat(f); err == nil && fi.Mode().IsRegular() {
			return f
		}
	}

	return ""
}

func parseConf(c *clientConf, path string) {
	f, err := os.Open(path)
	if err != nil {
		return
	}
	defer f.Close()

	s := bufio.NewScanner(f)
	for s.Scan() {
		l := strings.TrimSpace(s.Text())
		if l == "" || l[0] == '#' || l[0] == ';' || l[0] == '[' {
			continue
		}

		k, v, ok := strings.Cut(l, "=")
		if !ok {
			continue
		}

		switch v = strings.TrimSpace(v); strings.TrimSpace(k) {
		case "default-server":
			c.defaultServer = v
		case "default-sink":
			c.defaultSink = v
		case "default-source":
			c.defaultSource = v
		case "cookie-file":
			c.cookieFile = v
		}
	}
}

func loadConf() clientConf {
	var c clientConf

	if f := configFile(); f != "" {
		parseConf(&c, f)

		if d, err := os.ReadDir(f + ".d"); err == nil {
			var names []string

			for _, e := range d {
				if strings.HasSuffix(e.Name(), ".conf") {
					names = append(names, e.Name())
				}
			}

			sort.Strings(names)

			for _, n := range names {
				parseConf(&c, filepath.Join(f+".d", n))
			}
		}
	}

	for env, dst := range map[string]*string{"PULSE_SERVER": &c.defaultServer, "PULSE_SINK": &c.defaultSink, "PULSE_SOURCE": &c.defaultSource} {
		if v := os.Getenv(env); v != "" {
			*dst = v
		}
	}

	return c
}

func machineID() string {
	for _, f := range []string{"/etc/machine-id", "/var/lib/dbus/machine-id"} {
		if b, err := os.ReadFile(f); err == nil {
			if id := strings.TrimSpace(string(b)); id != "" {
				return id
			}
		}
	}

	h, _ := os.Hostname()

	return h
}

func parseServers(list string) []address {
	var out []address

	id := ""

	for _, s := range strings.Fields(list) {
		if strings.HasPrefix(s, "{") {
			end := strings.IndexByte(s, '}')
			if end < 0 {
				continue
			}

			if id == "" {
				id = machineID()
			}

			if s[1:end] != id {
				continue
			}

			s = s[end+1:]
		}

		if a, ok := parseServer(s); ok {
			out = append(out, a)
		}
	}

	return out
}

func parseServer(s string) (address, bool) {
	switch {
	case s == "":
		return address{}, false
	case strings.HasPrefix(s, "unix:"):
		return address{"unix", s[5:]}, len(s) > 5
	case s[0] == '/':
		return address{"unix", s}, true
	case strings.HasPrefix(s, "tcp4:"):
		return tcpAddress("tcp4", s[5:])
	case strings.HasPrefix(s, "tcp6:"):
		return tcpAddress("tcp6", s[5:])
	case strings.HasPrefix(s, "tcp:"):
		return tcpAddress("tcp", s[4:])
	}

	return tcpAddress("tcp", s)
}

func tcpAddress(network, s string) (address, bool) {
	if s == "" {
		return address{}, false
	}

	if _, _, err := net.SplitHostPort(s); err == nil {
		return address{network, s}, true
	}

	return address{network, net.JoinHostPort(strings.Trim(s, "[]"), defaultPort)}, true
}

func defaultServers() []address {
	var out []address

	add := func(p string) {
		for _, a := range out {
			if a.addr == p {
				return
			}
		}

		out = append(out, address{"unix", p})
	}

	if p := os.Getenv("PULSE_RUNTIME_PATH"); p != "" {
		add(filepath.Join(p, "native"))
	} else if x := os.Getenv("XDG_RUNTIME_DIR"); x != "" && ownedRuntimeDir(filepath.Join(x, "pulse")) {
		add(filepath.Join(x, "pulse", "native"))
	} else if h := homeDir(); h != "" {
		add(filepath.Join(h, ".config", "pulse", machineID()+"-runtime", "native"))
	}

	if p := userRuntimeSocket(); p != "" {
		add(p)
	}

	add("/var/run/pulse/native")

	return out
}

func servers(explicit string) ([]address, clientConf) {
	c := loadConf()

	list := explicit
	if list == "" {
		list = c.defaultServer
	}

	if list != "" {
		return parseServers(list), c
	}

	return defaultServers(), c
}

func readCookie(path string) ([]byte, bool) {
	b, err := os.ReadFile(path)
	if err != nil || len(b) < cookieSize {
		return nil, false
	}

	return b[:cookieSize], true
}

func loadCookie(c clientConf) []byte {
	var paths []string

	if p := os.Getenv("PULSE_COOKIE"); p != "" {
		paths = append(paths, p)
	}

	if c.cookieFile != "" {
		paths = append(paths, c.cookieFile)
	}

	if x := os.Getenv("XDG_CONFIG_HOME"); x != "" {
		paths = append(paths, filepath.Join(x, "pulse", "cookie"))
	}

	if h := homeDir(); h != "" {
		paths = append(paths, filepath.Join(h, ".config", "pulse", "cookie"), filepath.Join(h, ".pulse-cookie"))
	}

	for _, p := range paths {
		if b, ok := readCookie(p); ok {
			return b
		}
	}

	return make([]byte, cookieSize)
}
