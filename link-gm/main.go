// edex-link-gm: Google Messages (libgm) sidecar for eDEX Link. JSON lines over stdin/stdout.
// SPDX-License-Identifier: AGPL-3.0-or-later
package main

import (
	"bufio"
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"mime"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"time"

	"github.com/google/uuid"
	"github.com/rs/zerolog"
	"go.mau.fi/util/exhttp"

	"go.mau.fi/mautrix-gmessages/pkg/libgm"
	"go.mau.fi/mautrix-gmessages/pkg/libgm/events"
	"go.mau.fi/mautrix-gmessages/pkg/libgm/gmproto"
)

type request struct {
	Cmd          string          `json:"cmd"`
	ID           string          `json:"id,omitempty"`
	Session      json.RawMessage `json:"session,omitempty"`
	Limit        int64           `json:"limit,omitempty"`
	Conversation string          `json:"conversation,omitempty"`
	To           string          `json:"to,omitempty"`
	Text         string          `json:"text,omitempty"`
	// pair_google: the Google session cookies of messages.google.com and the BotGuard token
	// minted in that page (libgm.BotGuardExtractJS).
	Cookies  map[string]string `json:"cookies,omitempty"`
	BotGuard string            `json:"botguard,omitempty"`
	// Index of the Google account in a multi-login browser session ("1" for /u/1/).
	AuthUser string `json:"auth_user,omitempty"`
	// pair_google after an "attestation" event: the fresh BotGuard token for the same attempt
	Retry bool `json:"retry,omitempty"`
	// messages: page older than this message (libgm cursor: its id and µs timestamp)
	CursorID string `json:"cursor_id,omitempty"`
	CursorTS int64  `json:"cursor_ts,omitempty"`
	// send: local files to attach; react/read: the message
	Attachments []string `json:"attachments,omitempty"`
	Message     string   `json:"message,omitempty"`
	Emoji       string   `json:"emoji,omitempty"`
	Remove      bool     `json:"remove,omitempty"`
	// download: the attachment's media id and base64 key, and the file to write
	MediaID string `json:"media_id,omitempty"`
	Key     string `json:"key,omitempty"`
	Path    string `json:"path,omitempty"`
}

var (
	outMu sync.Mutex
	out   = json.NewEncoder(os.Stdout)
)

func emit(event string, id string, fields map[string]any) {
	if fields == nil {
		fields = map[string]any{}
	}
	fields["event"] = event
	if id != "" {
		fields["id"] = id
	}
	outMu.Lock()
	defer outMu.Unlock()
	_ = out.Encode(fields)
}

type sidecar struct {
	log  zerolog.Logger
	cli  *libgm.Client
	mu   sync.Mutex
	sims []*gmproto.SIMCard
	// a Google pairing is waiting for a BotGuard token (pair_google retry)
	attestPending bool
	// message ids already announced, so a status change (delivered, read on the phone) or a
	// replay after a reconnect does not notify again
	seen   *seenSet
	ctx    context.Context
	cancel context.CancelFunc
	// conversations seen (names, participants), for sender names on messages
	convs map[string]*gmproto.Conversation
	// live message events, emitted in order by one worker (it may look a conversation up)
	live chan *libgm.WrappedMessage
}

func (s *sidecar) newClient(auth *libgm.AuthData) {
	if s.cli != nil {
		s.cli.Disconnect()
	}
	s.cli = libgm.NewClient(auth, nil, s.log, exhttp.ClientSettings{})
	s.cli.SetEventHandler(s.onEvent)
}

func (s *sidecar) emitSession() {
	blob, err := json.Marshal(s.cli.AuthData)
	if err != nil {
		emit("error", "", map[string]any{"error": "session: " + err.Error()})
		return
	}
	emit("session", "", map[string]any{"session": json.RawMessage(blob)})
}

func (s *sidecar) onEvent(evt any) {
	switch e := evt.(type) {
	case *events.ClientReady:
		emit("ready", "", map[string]any{"conversations": len(e.Conversations)})
	case *events.AuthTokenRefreshed:
		s.emitSession()
	case *gmproto.Settings:
		s.mu.Lock()
		s.sims = e.GetSIMCards()
		s.mu.Unlock()
		var own []string
		for _, sim := range e.GetSIMCards() {
			if n := sim.GetSIMData().GetFormattedPhoneNumber(); n != "" {
				own = append(own, n)
			}
		}
		emit("settings", "", map[string]any{"own_numbers": own, "sims": len(e.GetSIMCards())})
	case *libgm.WrappedMessage:
		s.live <- e
	case *gmproto.Conversation:
		s.rememberConv(e)
		emit("conversation", "", map[string]any{"conversation": s.convJSON(e)})
	case *events.PhoneNotResponding:
		emit("phone", "", map[string]any{"responding": false})
	case *events.PhoneRespondingAgain:
		emit("phone", "", map[string]any{"responding": true})
	case *events.ListenFatalError:
		emit("error", "", map[string]any{"error": "listen: " + e.Error.Error(), "fatal": true})
	case *events.GaiaLoggedOut:
		emit("error", "", map[string]any{"error": "signed out of the Google account; pair again", "fatal": true})
	case *gmproto.RevokePairData:
		emit("unpaired", "", map[string]any{"by": "phone"})
	default:
		s.log.Debug().Type("type", evt).Msg("event")
	}
}

// seenSet remembers the last max message ids (oldest forgotten first).
type seenSet struct {
	ids   map[string]struct{}
	order []string
	max   int
}

func newSeenSet(max int) *seenSet {
	return &seenSet{ids: make(map[string]struct{}, max), max: max}
}

// add records id and reports whether it was new.
func (s *seenSet) add(id string) bool {
	if _, ok := s.ids[id]; ok {
		return false
	}
	if len(s.order) >= s.max {
		delete(s.ids, s.order[0])
		s.order = s.order[1:]
	}
	s.ids[id] = struct{}{}
	s.order = append(s.order, id)
	return true
}

// shouldNotify: only the first event of an incoming message that is not a replay of an old,
// already delivered event and has not been read on the phone yet. Google sends a message again
// on every status change, and replays unacknowledged events whenever the long poll restarts.
func (s *seenSet) shouldNotify(m *gmproto.Message, old bool) bool {
	id := m.GetMessageID()
	if id == "" {
		return !old && !m.GetSenderParticipant().GetIsMe()
	}
	isNew := s.add(id)
	if old || m.GetSenderParticipant().GetIsMe() {
		return false
	}
	if m.GetMessageStatus().GetStatus() == gmproto.MessageStatusType_INCOMING_DISPLAYED {
		return false
	}
	return isNew
}

// liveMessages emits live message events in order, with the conversation's names.
func (s *sidecar) liveMessages() {
	for e := range s.live {
		c := s.conv(e.GetConversationID(), false)
		if m := s.messageJSON(e.Message, c); m != nil {
			s.mu.Lock()
			m["notify"] = s.seen.shouldNotify(e.Message, e.IsOld)
			s.mu.Unlock()
			emit("message", "", map[string]any{"message": m, "old": e.IsOld})
		}
	}
}

func (s *sidecar) rememberConv(c *gmproto.Conversation) {
	if c == nil || c.GetConversationID() == "" {
		return
	}
	s.mu.Lock()
	s.convs[c.GetConversationID()] = c
	s.mu.Unlock()
}

// conv is the conversation from the cache, or asked from the phone (fetch) when unknown.
func (s *sidecar) conv(id string, fetch bool) *gmproto.Conversation {
	s.mu.Lock()
	c := s.convs[id]
	s.mu.Unlock()
	if c != nil || id == "" || s.cli == nil {
		return c
	}
	ctx, cancel := context.WithTimeout(s.ctx, 20*time.Second)
	defer cancel()
	c, err := s.cli.GetConversation(ctx, id)
	if err != nil {
		if fetch {
			s.log.Debug().Err(err).Str("conv", id).Msg("get conversation")
		}
		return nil
	}
	s.rememberConv(c)
	return c
}

func participantName(p *gmproto.Participant) string {
	if n := p.GetFullName(); n != "" {
		return n
	}
	if n := p.GetFirstName(); n != "" {
		return n
	}
	if n := p.GetFormattedNumber(); n != "" {
		return n
	}
	return p.GetID().GetNumber()
}

// status maps Google's message status onto the shared vocabulary (PROTOCOL §9.3 plus
// "delivered"); "" marks the system lines (tombstones) that are not messages.
func status(t gmproto.MessageStatusType) string {
	n := t.String()
	switch {
	case strings.Contains(n, "TOMBSTONE"):
		return ""
	case n == "MESSAGE_DELETED" || strings.HasSuffix(n, "_DELETED"):
		return "deleted"
	case n == "OUTGOING_COMPLETE":
		return "sent"
	case n == "OUTGOING_DELIVERED":
		return "delivered"
	case n == "OUTGOING_DISPLAYED", n == "INCOMING_DISPLAYED":
		return "read"
	case strings.HasPrefix(n, "OUTGOING_FAILED"), n == "OUTGOING_CANCELED", n == "OUTGOING_RESTRICTED":
		return "failed"
	case strings.HasPrefix(n, "OUTGOING_"):
		return "sending"
	default:
		return "received"
	}
}

func (s *sidecar) messageJSON(m *gmproto.Message, c *gmproto.Conversation) map[string]any {
	st := status(m.GetMessageStatus().GetStatus())
	if st == "" {
		return nil
	}
	text := ""
	parts := []map[string]any{}
	for _, info := range m.GetMessageInfo() {
		if mc := info.GetMessageContent(); mc != nil {
			if text != "" {
				text += "\n"
			}
			text += mc.GetContent()
		}
		if media := info.GetMediaContent(); media != nil {
			id := media.GetMediaID()
			key := media.GetDecryptionKey()
			if id == "" {
				id, key = media.GetThumbnailMediaID(), media.GetThumbnailDecryptionKey()
			}
			parts = append(parts, map[string]any{
				"id":   id,
				"key":  base64.StdEncoding.EncodeToString(key),
				"name": media.GetMediaName(),
				"mime": media.GetMimeType(),
				"size": media.GetSize(),
			})
		}
	}
	me := map[string]bool{}
	names := map[string]string{}
	for _, p := range c.GetParticipants() {
		id := p.GetID().GetParticipantID()
		names[id] = participantName(p)
		if p.GetIsMe() {
			me[id] = true
		}
	}
	if d := c.GetDefaultOutgoingID(); d != "" {
		me[d] = true
	}
	reactions := []map[string]any{}
	for _, r := range m.GetReactions() {
		emoji := r.GetData().GetUnicode()
		if emoji == "" {
			emoji = r.GetData().GetType().Unicode()
		}
		mine := false
		for _, p := range r.GetParticipantIDs() {
			mine = mine || me[p]
		}
		reactions = append(reactions, map[string]any{"emoji": emoji, "count": len(r.GetParticipantIDs()), "from_me": mine})
	}
	fromMe := m.GetSenderParticipant().GetIsMe()
	sender := m.GetParticipantID()
	senderName := names[sender]
	if senderName == "" && m.GetSenderParticipant() != nil {
		senderName = participantName(m.GetSenderParticipant())
	}
	if fromMe {
		senderName = ""
	} else if senderName == "" {
		senderName = c.GetName()
	}
	return map[string]any{
		"id":                m.GetMessageID(),
		"tmp_id":            m.GetTmpID(), // our own sends: the id before Google assigns the real one
		"conversation":      m.GetConversationID(),
		"conversation_name": c.GetName(),
		"from_me":           fromMe,
		"sender":            sender,
		"sender_name":       senderName,
		"text":              text,
		"time":              m.GetTimestamp() / 1000, // µs → ms
		"ts":                m.GetTimestamp(),        // µs, for the history cursor
		"status":            st,
		"gm_status":         m.GetMessageStatus().GetStatus().String(),
		"attachments":       parts,
		"reactions":         reactions,
	}
}

func (s *sidecar) convJSON(c *gmproto.Conversation) map[string]any {
	var addresses, names []string
	for _, p := range c.GetParticipants() {
		if p.GetIsMe() {
			continue
		}
		if n := p.GetFormattedNumber(); n != "" {
			addresses = append(addresses, n)
		} else if n := p.GetID().GetNumber(); n != "" {
			addresses = append(addresses, n)
		}
		names = append(names, participantName(p))
	}
	return map[string]any{
		"id":        c.GetConversationID(),
		"name":      c.GetName(),
		"snippet":   c.GetLatestMessage().GetDisplayContent(),
		"time":      c.GetLastMessageTimestamp() / 1000,
		"unread":    c.GetUnread(),
		"rcs":       c.GetType() == gmproto.ConversationType_RCS,
		"group":     c.GetIsGroupChat(),
		"addresses": addresses,
		"names":     names,
	}
}

func (s *sidecar) pair(id string) {
	s.newClient(libgm.NewAuthData())
	paired := make(chan *gmproto.PairedData, 1)
	cb := func(d *gmproto.PairedData) { paired <- d }
	s.cli.PairCallback.Store(&cb)
	if err := s.cli.FetchConfig(s.ctx); err != nil {
		emit("error", id, map[string]any{"error": "config: " + err.Error()})
		return
	}
	qr, err := s.cli.StartLogin(s.ctx)
	if err != nil {
		emit("error", id, map[string]any{"error": "start: " + err.Error()})
		return
	}
	emit("qr", id, map[string]any{"url": qr})
	for tries := 0; tries < 10; tries++ {
		select {
		case d := <-paired:
			emit("paired", id, map[string]any{"phone": d.GetMobile().GetSourceID()})
			s.emitSession()
			s.reconnectFresh(id)
			return
		case <-time.After(30 * time.Second):
			qr, err = s.cli.RefreshPhoneRelay()
			if err != nil {
				emit("error", id, map[string]any{"error": "refresh: " + err.Error()})
				return
			}
			emit("qr", id, map[string]any{"url": qr})
		}
	}
	emit("error", id, map[string]any{"error": "pairing timed out"})
}

func (s *sidecar) phoneCount(cookies map[string]string, authUser string) (int, error) {
	auth := libgm.NewAuthData()
	copied := make(map[string]string, len(cookies))
	for k, v := range cookies {
		copied[k] = v
	}
	auth.SetCookies(copied)
	auth.AuthUser = authUser
	cli := libgm.NewClient(auth, nil, s.log, exhttp.ClientSettings{})
	if err := cli.FetchConfig(s.ctx); err != nil {
		return 0, err
	}
	return cli.GaiaPhoneCount(s.ctx)
}

// checkGoogle tests Google cookies without starting a pairing: it reports how many phones
// Google lists for the account (0 means the account has no phone with Messages paired to it).
func (s *sidecar) checkGoogle(id string, cookies map[string]string, authUser string) {
	auth := libgm.NewAuthData()
	auth.SetCookies(cookies)
	auth.AuthUser = authUser
	cli := libgm.NewClient(auth, nil, s.log, exhttp.ClientSettings{})
	if err := cli.FetchConfig(s.ctx); err != nil {
		emit("error", id, map[string]any{"error": "config: " + err.Error()})
		return
	}
	n, err := cli.GaiaPhoneCount(s.ctx)
	if err != nil {
		emit("error", id, map[string]any{"error": "check: " + err.Error()})
		return
	}
	emit("checked", id, map[string]any{"phones": n})
}

// pairGoogle pairs through the Google account (Google Messages' "Device pairing" with account
// sign-in): an emoji is shown here and the user taps the same emoji on the phone.
func (s *sidecar) pairGoogle(id string, cookies map[string]string, botguard, authUser string, retry bool) {
	var token *libgm.BotGuardToken
	if botguard != "" {
		t, err := libgm.ParseBotGuardToken(botguard)
		if err != nil {
			emit("error", id, map[string]any{"error": "botguard: " + err.Error()})
			return
		}
		token = t
	}
	s.mu.Lock()
	pending := s.attestPending
	s.attestPending = false
	s.mu.Unlock()
	if retry {
		// Google asked for attestation on the previous call: answer it on the same client (same
		// keys), with a token minted after that answer, marked as the retry.
		if !pending || s.cli == nil || token == nil {
			emit("error", id, map[string]any{"error": "no pairing waiting for a BotGuard token"})
			return
		}
		token.Token.IsRetry = 1
	} else {
		auth := libgm.NewAuthData()
		auth.SetCookies(cookies)
		auth.AuthUser = authUser
		s.newClient(auth)
		if err := s.cli.FetchConfig(s.ctx); err != nil {
			emit("error", id, map[string]any{"error": "config: " + err.Error()})
			return
		}
		// Check the cookies first (on a separate client, so the pairing client stays untouched):
		// a bad session or an account without the phone fails here with a clear message.
		if n, err := s.phoneCount(cookies, authUser); err != nil {
			emit("error", id, map[string]any{"error": "google session rejected: " + err.Error()})
			return
		} else if n == 0 {
			emit("error", id, map[string]any{"error": "this Google account has no phone with Google Messages (wrong account?)"})
			return
		}
	}
	emoji, sess, err := s.cli.StartGaiaPairing(s.ctx, s.ctx, token)
	if err != nil && errors.Is(err, events.ErrAttestationRequired) && token != nil {
		emit("error", id, map[string]any{"error": "Google refused the pairing (error 49, attestation required); try again later"})
		return
	}
	if err != nil && errors.Is(err, events.ErrAttestationRequired) && !retry {
		// Google wants a BotGuard token minted now; the caller answers with pair_google retry.
		s.mu.Lock()
		s.attestPending = true
		s.mu.Unlock()
		emit("attestation", id, map[string]any{})
		return
	}
	if err != nil {
		emit("error", id, map[string]any{"error": "start: " + err.Error()})
		return
	}
	emit("emoji", id, map[string]any{"emoji": emoji, "image": libgm.GetEmojiSVG(emoji)})
	phone, err := s.cli.FinishGaiaPairing(s.ctx, sess)
	if err != nil {
		emit("error", id, map[string]any{"error": "finish: " + err.Error()})
		return
	}
	emit("paired", id, map[string]any{"phone": phone})
	s.emitSession()
	s.reconnectFresh(id)
}

// reconnectFresh drops the pairing client and connects a new one from the saved session, as the
// phone expects (reusing the pairing client leaves the phone not answering requests).
func (s *sidecar) reconnectFresh(id string) {
	auth := s.cli.AuthData
	s.cli.Disconnect()
	time.Sleep(2 * time.Second)
	s.newClient(auth)
	if err := s.cli.Connect(s.ctx); err != nil {
		emit("error", id, map[string]any{"error": "connect: " + err.Error()})
	}
}

func (s *sidecar) load(id string, blob json.RawMessage) {
	auth := libgm.NewAuthData()
	if err := json.Unmarshal(blob, auth); err != nil {
		emit("error", id, map[string]any{"error": "session: " + err.Error()})
		return
	}
	s.newClient(auth)
	if err := s.cli.Connect(s.ctx); err != nil {
		emit("error", id, map[string]any{"error": "connect: " + err.Error()})
	}
}

func (s *sidecar) conversations(id string, limit int64) {
	if limit <= 0 {
		limit = 25
	}
	resp, err := s.cli.ListConversations(s.ctx, &gmproto.ListConversationsRequest{Count: limit, Folder: gmproto.ListConversationsRequest_INBOX})
	if err != nil {
		emit("error", id, map[string]any{"error": "list: " + err.Error()})
		return
	}
	items := []map[string]any{}
	for _, c := range resp.GetConversations() {
		s.rememberConv(c)
		items = append(items, s.convJSON(c))
	}
	emit("conversations", id, map[string]any{"items": items})
}

// messages pages back through a conversation: without a cursor the newest `limit`, with one the
// `limit` before that message. `more` and the next cursor come from Google's answer.
func (s *sidecar) messages(id, conv string, limit int64, cursorID string, cursorTS int64) {
	if limit <= 0 {
		limit = 50
	}
	var cursor *gmproto.Cursor
	if cursorID != "" {
		cursor = &gmproto.Cursor{LastItemID: cursorID, LastItemTimestamp: cursorTS}
	}
	resp, err := s.cli.FetchMessages(s.ctx, conv, limit, cursor)
	if err != nil {
		emit("error", id, map[string]any{"error": "fetch: " + err.Error()})
		return
	}
	c := s.conv(conv, true)
	items := []map[string]any{}
	for _, m := range resp.GetMessages() {
		if j := s.messageJSON(m, c); j != nil {
			items = append(items, j)
		}
	}
	out := map[string]any{"conversation": conv, "items": items, "more": false}
	// Google answers a cursor while there is more history; tombstones dropped above still
	// count for the page, so the cursor (not len(items)) is what tells.
	if next := resp.GetCursor(); next != nil && next.GetLastItemID() != "" && len(resp.GetMessages()) > 0 {
		out["more"] = true
		out["cursor_id"] = next.GetLastItemID()
		out["cursor_ts"] = next.GetLastItemTimestamp()
	}
	emit("messages", id, out)
}

func mimeOf(path string, data []byte) string {
	if t := mime.TypeByExtension(strings.ToLower(filepath.Ext(path))); t != "" {
		return strings.SplitN(t, ";", 2)[0]
	}
	return strings.SplitN(http.DetectContentType(data), ";", 2)[0]
}

func (s *sidecar) send(id, conv, to, text string, attachments []string) {
	var c *gmproto.Conversation
	var err error
	if conv == "" {
		var r *gmproto.GetOrCreateConversationResponse
		r, err = s.cli.GetOrCreateConversation(s.ctx, &gmproto.GetOrCreateConversationRequest{
			Numbers: []*gmproto.ContactNumber{{MysteriousInt: 7, Number: to, Number2: to}},
		})
		c = r.GetConversation()
	} else {
		c, err = s.cli.GetConversation(s.ctx, conv)
	}
	if err != nil {
		emit("sent", id, map[string]any{"ok": false, "error": fmt.Sprintf("conversation: %v", err)})
		return
	}
	if c == nil {
		emit("sent", id, map[string]any{"ok": false, "error": "conversation: Google found no conversation for that number"})
		return
	}
	var infos []*gmproto.MessageInfo
	for _, path := range attachments {
		data, err := os.ReadFile(path)
		if err != nil {
			emit("sent", id, map[string]any{"ok": false, "error": "attachment: " + err.Error()})
			return
		}
		media, err := s.cli.UploadMedia(s.ctx, data, filepath.Base(path), mimeOf(path, data))
		if err != nil {
			emit("sent", id, map[string]any{"ok": false, "error": "upload: " + err.Error()})
			return
		}
		infos = append(infos, &gmproto.MessageInfo{Data: &gmproto.MessageInfo_MediaContent{MediaContent: media}})
	}
	var content *gmproto.MessagePayloadContent
	if text != "" {
		content = &gmproto.MessagePayloadContent{MessageContent: &gmproto.MessageContent{Content: text}}
	}
	tmp := "tmp_" + uuid.NewString()[:12]
	req := &gmproto.SendMessageRequest{
		ConversationID: c.GetConversationID(),
		MessagePayload: &gmproto.MessagePayload{
			TmpID:                 tmp,
			MessagePayloadContent: content,
			MessageInfo:           infos,
			ConversationID:        c.GetConversationID(),
			ParticipantID:         c.GetDefaultOutgoingID(),
			TmpID2:                tmp,
		},
		SIMPayload: s.simFor(c),
		TmpID:      tmp,
	}
	resp, err := s.cli.SendMessage(s.ctx, req)
	if err != nil {
		emit("sent", id, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	ok := resp.GetStatus() == gmproto.SendMessageResponse_SUCCESS
	emit("sent", id, map[string]any{"ok": ok, "status": resp.GetStatus().String(), "conversation": c.GetConversationID(), "tmp_id": tmp})
}

func (s *sidecar) react(id, conv, msg, emoji string, remove bool) {
	action := gmproto.SendReactionRequest_ADD
	if remove {
		action = gmproto.SendReactionRequest_REMOVE
	}
	req := &gmproto.SendReactionRequest{MessageID: msg, ReactionData: gmproto.MakeReactionData(emoji), Action: action}
	if c := s.conv(conv, true); c != nil {
		req.SIMPayload = s.simFor(c)
	}
	resp, err := s.cli.SendReaction(s.ctx, req)
	if err != nil {
		emit("reacted", id, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	emit("reacted", id, map[string]any{"ok": resp.GetSuccess()})
}

// read marks a conversation read up to `msg` (its latest message when empty).
func (s *sidecar) read(id, conv, msg string) {
	if msg == "" {
		if c := s.conv(conv, true); c != nil {
			msg = c.GetLatestMessageID()
		}
	}
	if msg == "" {
		emit("read", id, map[string]any{"ok": false, "error": "no message to mark read"})
		return
	}
	if err := s.cli.MarkRead(s.ctx, conv, msg); err != nil {
		emit("read", id, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	emit("read", id, map[string]any{"ok": true, "conversation": conv})
}

// download fetches and decrypts an attachment into `path` (written whole, then renamed).
func (s *sidecar) download(id, mediaID, key, path string) {
	k, err := base64.StdEncoding.DecodeString(key)
	if err != nil || len(k) == 0 || mediaID == "" || path == "" {
		emit("downloaded", id, map[string]any{"ok": false, "error": "bad download request"})
		return
	}
	body, err := s.cli.DownloadMedia(s.ctx, mediaID, k)
	if err != nil {
		emit("downloaded", id, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	defer body.Close()
	tmp := path + ".part"
	f, err := os.OpenFile(tmp, os.O_CREATE|os.O_TRUNC|os.O_WRONLY, 0o600)
	if err != nil {
		emit("downloaded", id, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	n, err := io.Copy(f, body)
	if cerr := f.Close(); err == nil {
		err = cerr
	}
	if err == nil {
		err = os.Rename(tmp, path)
	}
	if err != nil {
		_ = os.Remove(tmp)
		emit("downloaded", id, map[string]any{"ok": false, "error": err.Error()})
		return
	}
	emit("downloaded", id, map[string]any{"ok": true, "path": path, "size": n})
}

func (s *sidecar) simFor(c *gmproto.Conversation) *gmproto.SIMPayload {
	s.mu.Lock()
	defer s.mu.Unlock()
	for _, sim := range s.sims {
		if sim.GetSIMParticipant().GetID() == c.GetDefaultOutgoingID() {
			return sim.GetSIMData().GetSIMPayload()
		}
	}
	if len(s.sims) > 0 {
		return s.sims[0].GetSIMData().GetSIMPayload()
	}
	return nil
}

func main() {
	level := zerolog.WarnLevel
	if os.Getenv("EDEX_LINK_GM_DEBUG") != "" {
		level = zerolog.DebugLevel
	}
	s := &sidecar{
		log:   zerolog.New(os.Stderr).Level(level).With().Timestamp().Logger(),
		seen:  newSeenSet(2048),
		convs: map[string]*gmproto.Conversation{},
		live:  make(chan *libgm.WrappedMessage, 256),
	}
	go s.liveMessages()
	s.ctx, s.cancel = context.WithCancel(s.log.WithContext(context.Background()))
	emit("hello", "", map[string]any{"version": "0.2.0", "libgm": "v0.2612.0"})
	in := bufio.NewScanner(os.Stdin)
	in.Buffer(make([]byte, 1<<20), 16<<20)
	for in.Scan() {
		var r request
		if err := json.Unmarshal(in.Bytes(), &r); err != nil {
			emit("error", "", map[string]any{"error": "bad request: " + err.Error()})
			continue
		}
		if r.Cmd != "pair" && r.Cmd != "pair_google" && r.Cmd != "check_google" && r.Cmd != "load" && (s.cli == nil || !s.cli.IsLoggedIn()) {
			emit("error", r.ID, map[string]any{"error": "not paired"})
			continue
		}
		switch r.Cmd {
		case "pair":
			go s.pair(r.ID)
		case "pair_google":
			go s.pairGoogle(r.ID, r.Cookies, r.BotGuard, r.AuthUser, r.Retry)
		case "check_google":
			go s.checkGoogle(r.ID, r.Cookies, r.AuthUser)
		case "load":
			s.load(r.ID, r.Session)
		case "conversations":
			go s.conversations(r.ID, r.Limit)
		case "messages":
			go s.messages(r.ID, r.Conversation, r.Limit, r.CursorID, r.CursorTS)
		case "send":
			go s.send(r.ID, r.Conversation, r.To, r.Text, r.Attachments)
		case "react":
			go s.react(r.ID, r.Conversation, r.Message, r.Emoji, r.Remove)
		case "read":
			go s.read(r.ID, r.Conversation, r.Message)
		case "download":
			go s.download(r.ID, r.MediaID, r.Key, r.Path)
		case "unpair":
			err := s.cli.Unpair(s.ctx)
			emit("unpaired", r.ID, map[string]any{"by": "laptop", "error": fmt.Sprint(err)})
		default:
			emit("error", r.ID, map[string]any{"error": "unknown cmd " + r.Cmd})
		}
	}
	s.cancel()
}
