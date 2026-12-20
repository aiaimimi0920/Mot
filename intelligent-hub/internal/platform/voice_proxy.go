package platform

import (
	"bytes"
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"net/url"
)

func (g *Gateway) voiceRoutes(mux *http.ServeMux) {
	mux.HandleFunc("/api/v1/voice/status", func(w http.ResponseWriter, r *http.Request) {
		if !g.requireOperator(w, r) {
			return
		}
		if r.Method != http.MethodGet {
			writeErr(w, http.StatusMethodNotAllowed, "GET required")
			return
		}
		g.proxyVoiceDaemon(r.Context(), w, http.MethodGet, "/voice/v1/status?since_seq=18446744073709551615", nil)
	})

	mux.HandleFunc("/api/v1/voice/config", func(w http.ResponseWriter, r *http.Request) {
		if !g.requireOperator(w, r) {
			return
		}
		if r.Method == http.MethodGet {
			g.proxyVoiceDaemon(r.Context(), w, http.MethodGet, "/voice/v1/config", nil)
			return
		}
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "GET or POST required")
			return
		}
		g.forwardVoiceWrite(w, r, "/voice/v1/config")
	})

	mux.HandleFunc("/api/v1/voice/mode", func(w http.ResponseWriter, r *http.Request) {
		if !g.requireOperator(w, r) {
			return
		}
		if r.Method != http.MethodPost {
			writeErr(w, http.StatusMethodNotAllowed, "POST required")
			return
		}
		g.forwardVoiceWrite(w, r, "/voice/v1/mode")
	})
}

func (g *Gateway) forwardVoiceWrite(w http.ResponseWriter, r *http.Request, path string) {
	// Admission precedes body allocation. A slow upload may outlive logout;
	// recheck the same session before substituting the daemon credential.
	raw, ok := readVoiceRequestBody(w, r)
	if ok && g.requireOperator(w, r) {
		g.proxyVoiceDaemon(r.Context(), w, http.MethodPost, path, raw)
	}
}

func readVoiceRequestBody(w http.ResponseWriter, r *http.Request) ([]byte, bool) {
	raw, err := io.ReadAll(http.MaxBytesReader(w, r.Body, 1<<20))
	var tooLarge *http.MaxBytesError
	switch {
	case errors.As(err, &tooLarge):
		writeErr(w, http.StatusRequestEntityTooLarge, "voice request too large")
	case err != nil:
		writeErr(w, http.StatusBadRequest, "failed reading request body")
	case !json.Valid(raw) || !bytes.HasPrefix(bytes.TrimSpace(raw), []byte("{")):
		writeErr(w, http.StatusBadRequest, "voice request must be a JSON object")
	default:
		return raw, true
	}
	return nil, false
}

func (g *Gateway) proxyVoiceDaemon(ctx context.Context, w http.ResponseWriter, method, targetPath string, body []byte) {
	base, err := url.Parse(g.voiceDaemonURL)
	if err != nil || base.User != nil || (base.Hostname() != "127.0.0.1" && base.Hostname() != "::1") ||
		(base.Scheme != "http" && base.Scheme != "https") || base.Path != "" || base.RawQuery != "" ||
		base.ForceQuery || base.Fragment != "" {
		writeErr(w, http.StatusBadGateway, "invalid local voice daemon origin")
		return
	}
	if decoded, err := hex.DecodeString(g.voiceAdminToken); err != nil || len(decoded) != 32 {
		writeErr(w, http.StatusServiceUnavailable, "未配置有效的本机语音管理凭据")
		return
	}
	var reader io.Reader
	if len(body) > 0 {
		reader = bytes.NewReader(body)
	}
	req, err := http.NewRequestWithContext(ctx, method, g.voiceDaemonURL+targetPath, reader)
	if err != nil {
		writeErr(w, http.StatusInternalServerError, err.Error())
		return
	}
	if len(body) > 0 {
		req.Header.Set("Content-Type", "application/json")
	}
	req.Header.Set("Authorization", "Bearer "+g.voiceAdminToken)
	resp, err := g.voiceClient.Do(req)
	if err != nil {
		writeJSON(w, http.StatusOK, map[string]any{
			"ok":           false,
			"voice_online": false,
			"error":        "本地语音引擎 mot-voiced (" + g.voiceDaemonURL + ") 未在线: " + err.Error(),
		})
		return
	}
	defer resp.Body.Close()
	if resp.StatusCode == http.StatusUnauthorized || resp.StatusCode == http.StatusForbidden {
		writeErr(w, http.StatusBadGateway, "本机语音管理凭据未获授权")
		return
	}
	const maxVoiceResponse = 2 << 20
	raw, err := io.ReadAll(io.LimitReader(resp.Body, maxVoiceResponse+1))
	if err != nil || len(raw) > maxVoiceResponse || !json.Valid(raw) {
		writeErr(w, http.StatusBadGateway, "invalid voice daemon response")
		return
	}
	w.Header().Set("Content-Type", "application/json; charset=utf-8")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(resp.StatusCode)
	_, _ = w.Write(raw)
}
