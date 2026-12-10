package hub

import (
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/model"
	"github.com/aiaimimi0920/g2a-intelligent-hub/internal/store"
)

const companionReactionExtension = "org.mot.companion.reaction.v1"

func (e *Engine) projectSignificantContextInTx(d *store.HubStoreData, sess *store.SessionRecord, significantRev int64) model.ProjectedContext {
	ctx := e.projectContextInTx(d, sess, nil)
	if !containsString(sess.NegotiatedExtensions, companionReactionExtension) {
		return ctx
	}
	if ctx.ExtensionsData == nil {
		ctx.ExtensionsData = make(map[string]map[string]any)
	}
	ctx.ExtensionsData[companionReactionExtension] = map[string]any{"significant_rev": significantRev}
	return ctx
}
