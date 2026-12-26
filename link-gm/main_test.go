// SPDX-License-Identifier: AGPL-3.0-or-later
package main

import (
	"testing"

	"go.mau.fi/mautrix-gmessages/pkg/libgm/gmproto"
)

func msg(id string, me bool, status gmproto.MessageStatusType) *gmproto.Message {
	return &gmproto.Message{
		MessageID:         id,
		SenderParticipant: &gmproto.Participant{IsMe: me},
		MessageStatus:     &gmproto.MessageStatus{Status: status},
	}
}

func TestNotifyOncePerIncomingMessage(t *testing.T) {
	s := newSeenSet(16)
	if !s.shouldNotify(msg("1", false, gmproto.MessageStatusType_INCOMING_COMPLETE), false) {
		t.Fatal("a new incoming message notifies")
	}
	// the same message again when it is read on the phone, or delivered again
	if s.shouldNotify(msg("1", false, gmproto.MessageStatusType_INCOMING_DISPLAYED), false) {
		t.Fatal("a status change of a known message must not notify")
	}
	if s.shouldNotify(msg("1", false, gmproto.MessageStatusType_INCOMING_COMPLETE), false) {
		t.Fatal("a repeat must not notify")
	}
}

func TestNoNotifyForReplaysOwnOrRead(t *testing.T) {
	s := newSeenSet(16)
	if s.shouldNotify(msg("2", false, gmproto.MessageStatusType_INCOMING_COMPLETE), true) {
		t.Fatal("a replayed old event must not notify")
	}
	if s.shouldNotify(msg("2", false, gmproto.MessageStatusType_INCOMING_COMPLETE), false) {
		t.Fatal("a message first seen as a replay stays quiet afterwards")
	}
	if s.shouldNotify(msg("3", true, gmproto.MessageStatusType_OUTGOING_COMPLETE), false) {
		t.Fatal("own messages never notify")
	}
	if s.shouldNotify(msg("4", false, gmproto.MessageStatusType_INCOMING_DISPLAYED), false) {
		t.Fatal("a message already read on the phone must not notify")
	}
}

func TestSeenSetIsBounded(t *testing.T) {
	s := newSeenSet(2)
	s.add("a")
	s.add("b")
	s.add("c")
	if len(s.ids) != 2 || len(s.order) != 2 {
		t.Fatalf("seen set grew past its bound: %d ids", len(s.ids))
	}
	if !s.add("a") {
		t.Fatal("the oldest id is forgotten first")
	}
	if s.add("c") {
		t.Fatal("a recent id is still remembered")
	}
}
