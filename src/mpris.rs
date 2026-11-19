//! MPRIS: GNOME's top-bar media controls, lock screen and media keys.

use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use mpris_server::{LoopStatus, Metadata, PlaybackStatus, Player, Time, TrackId};

use crate::app::Ctx;
use crate::config::{APP_ID, APP_NAME};
use crate::library::Track;
use crate::player::{PlayState, Repeat};

pub fn start(ctx: &Rc<Ctx>) {
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let built = Player::builder(APP_ID)
            .identity(APP_NAME)
            .desktop_entry(APP_ID)
            .can_play(true)
            .can_pause(true)
            .can_go_next(true)
            .can_go_previous(true)
            .can_seek(true)
            .can_control(true)
            .can_raise(true)
            .can_quit(true)
            .build()
            .await;
        let p = match built {
            Ok(p) => p,
            Err(e) => {
                eprintln!("raag: MPRIS unavailable: {e}");
                return;
            }
        };
        let c = ctx.clone();
        p.connect_play_pause(move |_| c.player.play_pause());
        let c = ctx.clone();
        p.connect_play(move |_| c.player.play());
        let c = ctx.clone();
        p.connect_pause(move |_| c.player.pause());
        let c = ctx.clone();
        p.connect_stop(move |_| c.player.pause());
        let c = ctx.clone();
        p.connect_next(move |_| c.player.next());
        let c = ctx.clone();
        p.connect_previous(move |_| c.player.previous());
        let c = ctx.clone();
        p.connect_seek(move |_, offset| {
            let target = c.player.position_ms() as i64 + offset.as_millis();
            c.player.seek_ms(target.max(0) as u64);
        });
        let c = ctx.clone();
        p.connect_set_position(move |_, _, pos| c.player.seek_ms(pos.as_millis().max(0) as u64));
        let c = ctx.clone();
        p.connect_set_shuffle(move |_, on| c.set_shuffle(on));
        let c = ctx.clone();
        p.connect_set_loop_status(move |_, status| {
            c.set_repeat(match status {
                LoopStatus::None => Repeat::Off,
                LoopStatus::Track => Repeat::One,
                LoopStatus::Playlist => Repeat::All,
            })
        });
        let c = ctx.clone();
        p.connect_raise(move |_| c.raise());
        let c = ctx.clone();
        p.connect_quit(move |_| c.app.quit());

        let p = Rc::new(p);
        glib::spawn_future_local(p.run());
        ctx.mpris.replace(Some(p));

        // Publish whatever is already loaded (e.g. a restored session).
        let current = ctx
            .player
            .current()
            .and_then(|id| ctx.lib.borrow().get(id).cloned());
        set_track(&ctx, current.as_ref());
        set_state(&ctx, ctx.player.state());
    });
}

fn with_player(ctx: &Ctx, f: impl AsyncFnOnce(Rc<Player>) + 'static) {
    if let Some(p) = ctx.mpris.borrow().clone() {
        glib::spawn_future_local(async move { f(p).await });
    }
}

pub fn set_track(ctx: &Ctx, track: Option<&Track>) {
    let md = match track {
        Some(t) => {
            let mut b = Metadata::builder()
                .title(t.title.clone())
                .artist(t.artists.clone())
                .album(t.album.clone())
                .length(Time::from_millis(t.duration_ms as i64));
            if let Ok(id) = TrackId::try_from(format!("/io/github/taara_apps/Raag/track/{}", t.id))
            {
                b = b.trackid(id);
            }
            if let Some(uri) = ctx.covers.art_uri(t) {
                b = b.art_url(uri);
            }
            b.build()
        }
        None => Metadata::new(),
    };
    with_player(ctx, async move |p| {
        let _ = p.set_metadata(md).await;
    });
}

pub fn set_state(ctx: &Ctx, s: PlayState) {
    let status = match s {
        PlayState::Playing => PlaybackStatus::Playing,
        PlayState::Paused => PlaybackStatus::Paused,
        PlayState::Stopped => PlaybackStatus::Stopped,
    };
    with_player(ctx, async move |p| {
        let _ = p.set_playback_status(status).await;
    });
}

pub fn seeked(ctx: &Ctx, ms: u64) {
    with_player(ctx, async move |p| {
        let _ = p.seeked(Time::from_millis(ms as i64)).await;
    });
}
