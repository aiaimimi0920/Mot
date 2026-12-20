package platform

import (
	"errors"
	"net/http"
)

// A desktop profile is not a general-purpose provider directory. Even a
// successful login must not start spending credits before explicit binding.
// Called once, before installing handlers or starting the metering worker.
func (s *Store) StartDesktopSession(provider *RegisteredProvider) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.desktop || len(s.data.Providers) != 0 || len(s.data.Sessions) != 0 {
		return errors.New("desktop requires a dedicated profile without saved sessions or providers")
	}
	if err := s.validateDesktopLedger(); err != nil {
		return err
	}
	if provider != nil {
		p := *provider
		if !p.Online || p.ProviderID == "" || p.APIKey == "" || p.BaseURL == "" ||
			p.AllowInsecureHTTP || p.BaseCreditsPerCall < 0 || p.CreditsPer1KTokens < 0 {
			return errors.New("invalid desktop provider")
		}
		s.localProvider = &p // never part of persistedData
	}
	s.desktop = true
	return nil
}

func (s *Store) providerLocked(id string) *RegisteredProvider {
	if p := s.localProvider; p != nil && p.ProviderID == id {
		return p
	}
	return s.data.Providers[id]
}

func (s *Store) refreshLocalProviderLocked(p RegisteredProvider) (RegisteredProvider, error) {
	local := s.localProvider
	if local == nil || local.ProviderID != p.ProviderID || local.BaseURL != p.BaseURL ||
		local.APIKey != p.APIKey || p.AllowInsecureHTTP {
		return RegisteredProvider{}, errors.New("本次启动的服务商不可替换")
	}
	local.Online, local.AIConfigured, local.AIModel = p.Online, p.AIConfigured, p.AIModel
	local.PlannerMode = p.PlannerMode
	return local.Sanitized(), nil
}

// In setup mode expose only account creation and identity, never the device.
// In companion mode a fresh operator login is mandatory even for game routes.
func (g *Gateway) DesktopHandler(addr string) http.Handler {
	mux := g.Handler()
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Cache-Control", "no-store")
		origin := r.Header.Get("Origin")
		if r.Host != addr || (origin != "" && origin != "http://"+addr) {
			writeErr(w, http.StatusForbidden, "invalid desktop origin")
			return
		}
		switch r.URL.Path {
		case "/", "/api/v1/health", "/api/v1/auth/login", "/api/v1/auth/logout", "/api/v1/auth/me":
		case "/api/v1/auth/register":
			if g.operatorID != "" {
				writeErr(w, http.StatusForbidden, "请在账户设置模式注册")
				return
			}
		default:
			if !g.requireOperator(w, r) {
				return
			}
			if r.URL.Path == "/api/v1/providers" && r.Method != http.MethodGet {
				writeErr(w, http.StatusForbidden, "本次启动的服务商不可替换")
				return
			}
		}
		mux.ServeHTTP(w, r)
	})
}
