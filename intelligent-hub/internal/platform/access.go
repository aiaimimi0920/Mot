package platform

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
)

var errAuthSave = errors.New("账户状态未能保存，请稍后重试")

// ConfigureOperator is startup-only. A username, a registration and the
// order in which sessions logged in are not device administration grants.
func (g *Gateway) ConfigureOperator(id string) error {
	g.operatorID = ""
	if id == "" {
		return nil
	}
	if user, ok := g.store.GetUser(id); !ok || user.UserID != id {
		return fmt.Errorf("MOT_PLATFORM_OPERATOR_USER_ID must name an existing account ID in this platform store")
	}
	g.operatorID = id
	return nil
}

func (g *Gateway) isOperator(user PublicUser) bool {
	return g.operatorID != "" && g.operatorID == user.UserID
}

func (g *Gateway) requireOperator(w http.ResponseWriter, r *http.Request) bool {
	user, fresh, ok := g.store.authenticateSession(extractBearer(r))
	if !ok {
		writeErr(w, http.StatusUnauthorized, "请先登录商业化聚合平台账户")
		return false
	}
	if !g.isOperator(user) || !fresh {
		writeErr(w, http.StatusForbidden, "仅设备管理账户可使用此功能")
		return false
	}
	return true
}

func decodeObject(w http.ResponseWriter, r *http.Request, dest any) bool {
	decoder := json.NewDecoder(http.MaxBytesReader(w, r.Body, 64<<10))
	decoder.DisallowUnknownFields()
	if decoder.Decode(dest) != nil || decoder.Decode(new(any)) != io.EOF {
		writeErr(w, http.StatusBadRequest, "invalid JSON")
		return false
	}
	return true
}

func (g *Gateway) authRoutes(mux *http.ServeMux) {
	mux.HandleFunc("POST /api/v1/auth/register", func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			Username    string `json:"username"`
			Password    string `json:"password"`
			DisplayName string `json:"display_name"`
		}
		if !decodeObject(w, r, &req) {
			return
		}
		user, tok, err := g.store.Register(req.Username, req.Password, req.DisplayName)
		g.authResponse(w, user, tok, err, http.StatusBadRequest)
	})
	mux.HandleFunc("POST /api/v1/auth/login", func(w http.ResponseWriter, r *http.Request) {
		var req struct {
			Username    string `json:"username"`
			Password    string `json:"password"`
			DisplayName string `json:"display_name"` // existing UI payload
		}
		if !decodeObject(w, r, &req) {
			return
		}
		user, tok, err := g.store.Login(req.Username, req.Password)
		g.authResponse(w, user, tok, err, http.StatusUnauthorized)
	})
	mux.HandleFunc("POST /api/v1/auth/logout", func(w http.ResponseWriter, r *http.Request) {
		if tok := extractBearer(r); tok != "" {
			if err := g.store.Logout(tok); err != nil {
				writeErr(w, http.StatusServiceUnavailable, "本进程已注销，但未能持久保存。请在重启前重试注销")
				return
			}
		}
		writeJSON(w, http.StatusOK, map[string]any{"ok": true})
	})
	mux.HandleFunc("GET /api/v1/auth/me", func(w http.ResponseWriter, r *http.Request) {
		if user, fresh, ok := g.store.authenticateSession(extractBearer(r)); ok {
			writeJSON(w, http.StatusOK, map[string]any{"ok": true, "user": user, "operator": fresh && g.isOperator(user)})
		} else {
			writeErr(w, http.StatusUnauthorized, "请先登录商业化聚合平台账户")
		}
	})
}

func (g *Gateway) authResponse(w http.ResponseWriter, user PublicUser, token string, err error, status int) {
	if err != nil {
		if errors.Is(err, errAuthSave) {
			status = http.StatusServiceUnavailable
		}
		writeErr(w, status, err.Error())
		return
	}
	writeJSON(w, http.StatusOK, map[string]any{"ok": true, "user": user, "token": token, "operator": g.isOperator(user)})
}

// Admit before reading, but never hold the directory lock across a slow upload.
// Keep the whole probe/configuration and writeback atomic with respect to DELETE.
func (g *Gateway) startProviderChange(w http.ResponseWriter, r *http.Request, body any) bool {
	if !g.requireOperator(w, r) {
		return false
	}
	if body != nil && (!decodeObject(w, r, body) || !g.requireOperator(w, r)) {
		return false
	}
	if !g.providerMu.TryLock() {
		writeErr(w, http.StatusConflict, "正在更新服务商配置，请稍后重试")
		return false
	}
	return true
}

// Bind and unbind accept extra fields from older clients. Consume one bounded
// document through EOF, then use the live session, not the admission snapshot.
func (g *Gateway) readSlotWrite(w http.ResponseWriter, r *http.Request, body any) (PublicUser, bool) {
	if _, ok := g.requireUser(w, r); !ok {
		return PublicUser{}, false
	}
	d := json.NewDecoder(http.MaxBytesReader(w, r.Body, 64<<10))
	if d.Decode(body) != nil || d.Decode(new(any)) != io.EOF {
		writeErr(w, http.StatusBadRequest, "invalid JSON")
		return PublicUser{}, false
	}
	return g.requireUser(w, r)
}
