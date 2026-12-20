package platform

import (
	_ "embed"
	"html"
	"strings"
)

//go:embed platform_command.js
var platformCommandJS string

//go:embed platform_voice.js
var platformVoiceJS string

func RenderPlatformHTML(originAddr, coreAddr string) string {
	return renderPlatformHTML(originAddr, coreAddr, "")
}

func (g *Gateway) page() string {
	if !g.store.desktop {
		return RenderPlatformHTML(g.originAddr, g.coreAddr)
	}
	if g.operatorID == "" {
		return renderPlatformHTML("未启动", "未启动", "setup")
	}
	return renderPlatformHTML(g.originAddr, "进程内", "session")
}

func renderPlatformHTML(originAddr, coreAddr, mode string) string {
	out := strings.Replace(platformHTMLTemplate, "__PLATFORM_MODE__", mode, 1)
	out = strings.Replace(out, "/* PAID_COMMANDS */", platformCommandJS, 1)
	out = strings.Replace(out, "/* VOICE_SETTINGS */", platformVoiceJS, 1)
	out = strings.ReplaceAll(out, "__ORIGIN_ADDR__", html.EscapeString(originAddr))
	out = strings.ReplaceAll(out, "__CORE_ADDR__", html.EscapeString(coreAddr))
	return out
}
