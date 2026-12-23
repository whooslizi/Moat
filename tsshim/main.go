// Command tsshim is a minimal tsnet wrapper exported to the Rust core through a C ABI.
// Built with -buildmode=c-shared as libtsshim.so; the core dlopens it.
package main

/*
#include <stdint.h>
*/
import "C"

import (
	"context"
	"encoding/json"
	"io"
	"net"
	"net/netip"
	"os"
	"path/filepath"
	"sort"
	"sync"
	"sync/atomic"
	"syscall"
	"time"
	"unsafe"

	"tailscale.com/client/local"
	"tailscale.com/envknob"
	"tailscale.com/ipn"
	"tailscale.com/ipn/ipnstate"
	"tailscale.com/net/netmon"
	"tailscale.com/tailcfg"
	"tailscale.com/tsnet"
)

func main() {}

var (
	mu     sync.Mutex
	srv    *tsnet.Server
	lc     *local.Client
	ifaces atomic.Pointer[[]netmon.Interface]
)

func init() {
	// Android blocks net.Interfaces for apps; Kotlin supplies the list via ts_set_interfaces.
	netmon.RegisterInterfaceGetter(func() ([]netmon.Interface, error) {
		if p := ifaces.Load(); p != nil {
			return *p, nil
		}
		return nil, nil
	})
}

func ctx(d time.Duration) (context.Context, context.CancelFunc) {
	return context.WithTimeout(context.Background(), d)
}

//export ts_start
func ts_start(dir, controlURL, authKey, hostname *C.char) C.int {
	mu.Lock()
	defer mu.Unlock()
	if srv == nil {
		d := C.GoString(dir)
		// Android apps have no $HOME or $TMPDIR; tsnet and its deps look them up.
		os.Setenv("HOME", d)
		os.Setenv("TMPDIR", d)
		envknob.SetNoLogsNoSupport() // never upload logs (logtail is also compiled out)
		s := &tsnet.Server{
			Dir:        filepath.Join(d, "tsnet"),
			Hostname:   C.GoString(hostname),
			ControlURL: C.GoString(controlURL),
			AuthKey:    C.GoString(authKey),
			Logf:       func(string, ...any) {},
			UserLogf:   func(string, ...any) {},
		}
		if err := s.Start(); err != nil {
			return -1
		}
		c, err := s.LocalClient()
		if err != nil {
			s.Close()
			return -1
		}
		srv, lc = s, c
	}
	c := lc
	go func() {
		cx, cancel := ctx(30 * time.Second)
		defer cancel()
		// Wait for the backend to settle, then ask for a browser login URL if needed.
		for range 30 {
			st, err := c.StatusWithoutPeers(cx)
			if err == nil && st.BackendState == ipn.NeedsLogin.String() {
				c.StartLoginInteractive(cx)
				return
			}
			if err == nil && st.BackendState == ipn.Running.String() {
				return
			}
			time.Sleep(time.Second)
		}
	}()
	return 0
}

//export ts_logout
func ts_logout() {
	mu.Lock()
	defer mu.Unlock()
	if srv == nil {
		return
	}
	cx, cancel := ctx(10 * time.Second)
	defer cancel()
	lc.Logout(cx)
	srv.Close()
	srv, lc = nil, nil
}

type peerOut struct {
	ID         string   `json:"id"`
	Name       string   `json:"name"`
	DNS        string   `json:"dns"`
	OS         string   `json:"os"`
	IPs        []string `json:"ips"`
	Online     bool     `json:"online"`
	ExitOption bool     `json:"exit_option"`
	ExitActive bool     `json:"exit_active"`
	PublicKey  string   `json:"public_key"`
	Tags       []string `json:"tags"`
	Routes     []string `json:"routes"`
	Conn       string   `json:"conn"`      // direct ip:port, "relay <region>", or empty when idle
	LastSeen   string   `json:"last_seen"` // RFC 3339, only set when offline
}

type statusOut struct {
	State      string   `json:"state"`
	AuthURL    string   `json:"auth_url"`
	Tailnet    string   `json:"tailnet"`
	MagicDNS   string   `json:"magic_suffix"` // e.g. tail1234.ts.net; Android uses it as the tun search domain
	Self       *peerOut `json:"self,omitempty"`
	ExitNode   string   `json:"exit_node"`
	ExitOnline bool     `json:"exit_online"`
}

func peer(p *ipnstate.PeerStatus) peerOut {
	o := peerOut{ID: string(p.ID), Name: p.HostName, DNS: p.DNSName, OS: p.OS, Online: p.Online, ExitOption: p.ExitNodeOption, ExitActive: p.ExitNode}
	for _, a := range p.TailscaleIPs {
		o.IPs = append(o.IPs, a.String())
	}
	o.PublicKey = p.PublicKey.String()
	if p.Tags != nil {
		o.Tags = p.Tags.AsSlice()
	}
	if p.PrimaryRoutes != nil {
		for _, r := range p.PrimaryRoutes.All() {
			o.Routes = append(o.Routes, r.String())
		}
	}
	if p.CurAddr != "" {
		o.Conn = p.CurAddr
	} else if p.Relay != "" {
		o.Conn = "relay " + p.Relay
	}
	if !p.LastSeen.IsZero() {
		o.LastSeen = p.LastSeen.Format(time.RFC3339)
	}
	return o
}

func cjson(v any) *C.char {
	b, _ := json.Marshal(v)
	return C.CString(string(b)) // freed by Rust with free()
}

func client() *local.Client {
	mu.Lock()
	defer mu.Unlock()
	return lc
}

//export ts_status
func ts_status() *C.char {
	c := client()
	if c == nil {
		return cjson(statusOut{State: "Stopped"})
	}
	cx, cancel := ctx(5 * time.Second)
	defer cancel()
	st, err := c.StatusWithoutPeers(cx)
	if err != nil {
		return cjson(statusOut{State: "Error"})
	}
	o := statusOut{State: st.BackendState, AuthURL: st.AuthURL}
	if st.CurrentTailnet != nil {
		o.Tailnet = st.CurrentTailnet.Name
		if st.CurrentTailnet.MagicDNSEnabled {
			o.MagicDNS = st.CurrentTailnet.MagicDNSSuffix
		}
	}
	if st.Self != nil {
		p := peer(st.Self)
		o.Self = &p
	}
	if e := st.ExitNodeStatus; e != nil {
		o.ExitNode, o.ExitOnline = string(e.ID), e.Online
	}
	return cjson(o)
}

//export ts_peers
func ts_peers() *C.char {
	out := []peerOut{}
	if c := client(); c != nil {
		cx, cancel := ctx(5 * time.Second)
		defer cancel()
		if st, err := c.Status(cx); err == nil {
			for _, p := range st.Peer {
				out = append(out, peer(p))
			}
		}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return cjson(out)
}

//export ts_set_exit_node
func ts_set_exit_node(id *C.char) C.int {
	c := client()
	if c == nil {
		return -1
	}
	cx, cancel := ctx(10 * time.Second)
	defer cancel()
	_, err := c.EditPrefs(cx, &ipn.MaskedPrefs{
		Prefs:         ipn.Prefs{ExitNodeID: tailcfg.StableNodeID(C.GoString(id))},
		ExitNodeIDSet: true,
		ExitNodeIPSet: true,
	})
	if err != nil {
		return -1
	}
	return 0
}

type ifaceIn struct {
	Name     string   `json:"name"`
	Index    int      `json:"index"`
	MTU      int      `json:"mtu"`
	Up       bool     `json:"up"`
	Loopback bool     `json:"loopback"`
	Addrs    []string `json:"addrs"`
}

//export ts_set_interfaces
func ts_set_interfaces(js *C.char) {
	var in []ifaceIn
	if json.Unmarshal([]byte(C.GoString(js)), &in) != nil {
		return
	}
	out := make([]netmon.Interface, 0, len(in))
	for _, i := range in {
		var fl net.Flags
		if i.Up {
			fl |= net.FlagUp | net.FlagRunning | net.FlagMulticast
		}
		if i.Loopback {
			fl |= net.FlagLoopback
		}
		addrs := []net.Addr{}
		for _, a := range i.Addrs {
			if p, err := netip.ParsePrefix(a); err == nil {
				addrs = append(addrs, &net.IPNet{IP: p.Addr().AsSlice(), Mask: net.CIDRMask(p.Bits(), p.Addr().BitLen())})
			}
		}
		out = append(out, netmon.Interface{Interface: &net.Interface{Index: i.Index, MTU: i.MTU, Name: i.Name, Flags: fl}, AltAddrs: addrs})
	}
	ifaces.Store(&out)
}

func server() *tsnet.Server {
	mu.Lock()
	defer mu.Unlock()
	return srv
}

// ts_dial connects through tsnet and returns one end of a socketpair, or -1.
// With viaExit set it refuses unless an exit node is selected and online: fail closed, never direct.
//
//export ts_dial
func ts_dial(addr *C.char, udp, viaExit C.int) C.int {
	s, c := server(), client()
	if s == nil {
		return -1
	}
	cx, cancel := ctx(10 * time.Second)
	defer cancel()
	if viaExit != 0 {
		st, err := c.StatusWithoutPeers(cx)
		if err != nil || st.ExitNodeStatus == nil || !st.ExitNodeStatus.Online {
			return -1
		}
	}
	network, typ := "tcp", syscall.SOCK_STREAM
	if udp != 0 {
		network, typ = "udp", syscall.SOCK_DGRAM
	}
	up, err := s.Dial(cx, network, C.GoString(addr))
	if err != nil {
		return -1
	}
	fds, err := syscall.Socketpair(syscall.AF_UNIX, typ, 0)
	if err != nil {
		up.Close()
		return -1
	}
	syscall.CloseOnExec(fds[0])
	syscall.CloseOnExec(fds[1])
	f := os.NewFile(uintptr(fds[1]), "tsshim")
	local, err := net.FileConn(f)
	f.Close()
	if err != nil {
		up.Close()
		syscall.Close(fds[0])
		return -1
	}
	if udp != 0 {
		go pipePackets(local, up)
		go pipePackets(up, local)
	} else {
		go pipeStream(local, up)
		go pipeStream(up, local)
	}
	return C.int(fds[0])
}

func pipeStream(dst, src net.Conn) {
	io.Copy(dst, src)
	if cw, ok := dst.(interface{ CloseWrite() error }); ok {
		cw.CloseWrite()
	} else {
		dst.Close()
	}
	src.Close()
}

func pipePackets(dst, src net.Conn) {
	buf := make([]byte, 65535)
	defer dst.Close()
	defer src.Close()
	for {
		src.SetReadDeadline(time.Now().Add(2 * time.Minute)) // idle UDP flows end
		n, err := src.Read(buf)
		if err != nil {
			return
		}
		if _, err := dst.Write(buf[:n]); err != nil {
			return
		}
	}
}

// ts_dns sends one DNS message to Tailscale's resolver and writes the answer to out. Returns its length or -1.
// It calls the DNS manager directly: a tsnet Dial to 100.100.100.100 skips netstack's quad-100 intercept and never gets an answer.
//
//export ts_dns
func ts_dns(q *C.uint8_t, qlen C.int, out *C.uint8_t, outCap C.int) C.int {
	s := server()
	if s == nil {
		return -1
	}
	m, ok := s.Sys().DNSManager.GetOK()
	if !ok {
		return -1
	}
	cx, cancel := ctx(3 * time.Second)
	defer cancel()
	a, err := m.Query(cx, C.GoBytes(unsafe.Pointer(q), qlen), "udp", netip.AddrPort{})
	if err != nil || len(a) > int(outCap) {
		return -1
	}
	return C.int(copy(unsafe.Slice((*byte)(unsafe.Pointer(out)), int(outCap)), a))
}
