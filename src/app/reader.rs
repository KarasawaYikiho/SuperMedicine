//! Legacy callers submit receipt-checked turns. Cursor-aware callers use
//! server snapshots exclusively, never client-provided summary text.
use super::{Answer, App, AskOptions, Context, Conversation, Error, Result, conversation::Session};
use crate::checksum::sha256;
use serde::Deserialize;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

const RECENT_TURNS: usize = 256;
const MAX_HISTORY_PAIRS: usize = 3;
const MAX_ANSWER_CHARS: usize = 4000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReaderTurn {
    role: String,
    content: String,
}

pub(crate) struct PaperQuestion {
    pub message: String,
    pub page: u32,
    pub selection: String,
    pub history: Vec<ReaderTurn>,
}

#[derive(Clone, Default)]
pub(super) struct History(Arc<Mutex<VecDeque<String>>>);

fn receipt(session: &Session, question: &str, answer: &str) -> Result<String> {
    let fields = (session.reader_scope(), question.trim(), answer.trim());
    Ok(sha256(
        &serde_json::to_vec(&fields).map_err(|_| Error::Internal)?,
    ))
}

impl History {
    fn remember(&self, session: &Session, message: &str, answer: &str) -> Result<()> {
        let prefix: String = answer.trim().chars().take(MAX_ANSWER_CHARS).collect();
        let hash = receipt(session, message, &prefix)?;
        let mut cache = self.0.lock().map_err(|_| Error::Internal)?;
        if cache.len() == RECENT_TURNS {
            cache.pop_front();
        }
        cache.push_back(hash);
        Ok(())
    }

    fn contextualize(&self, session: &Session, question: &PaperQuestion) -> Result<String> {
        let message = question.message.trim();
        if message.is_empty() || message.chars().count() > 2000 {
            return Err(Error::Invalid("请填写 1 到 2000 字的问题。"));
        }
        if question.selection.chars().count() > 4000 {
            return Err(Error::Invalid("选文请控制在 4000 字以内。"));
        }
        let history = &question.history;
        if history.is_empty() {
            return Ok(message.into());
        }
        let invalid = || Error::ReaderHistoryExpired;
        if history.len() > MAX_HISTORY_PAIRS * 2 || !history.len().is_multiple_of(2) {
            return Err(invalid());
        }
        let mut turns = VecDeque::new();
        let mut available = 32_768 - message.len() - 256;
        for [user, assistant] in history.as_chunks::<2>().0.iter().rev() {
            if user.role != "user"
                || assistant.role != "assistant"
                || user.content.chars().count() > 2000
                || assistant.content.chars().count() > MAX_ANSWER_CHARS
            {
                return Err(invalid());
            }
            let hash = receipt(session, &user.content, &assistant.content)?;
            if !self.0.lock().map_err(|_| Error::Internal)?.contains(&hash) {
                return Err(invalid());
            }
            let turn = format!(
                "User: {}\nAssistant: {}\n",
                user.content.trim(),
                assistant.content.trim()
            );
            if turn.len() > available {
                // Keep a contiguous suffix of whole turns.
                available = 0;
            } else {
                available -= turn.len();
                turns.push_front(turn);
            }
        }
        let context: String = turns.into_iter().collect();
        Ok(format!(
            "{message}\n\nPrior turns for resolving references only. Cite only the current passages.\n{context}"
        ))
    }
}

impl App {
    pub(crate) async fn ask_paper(
        &self,
        ws: &str,
        instance: &str,
        paper_id: &str,
        question: PaperQuestion,
        options: AskOptions,
        conversation: Option<Conversation>,
    ) -> Result<(Answer, Option<Context>)> {
        if conversation.is_some() && !question.history.is_empty() {
            return Err(Error::Invalid("请勿同时提交会话标识和历史文本。"));
        }
        let with_cursor = conversation.is_some();
        let mut session = self.conversations.open(
            self,
            ws,
            instance,
            Some(paper_id),
            conversation.unwrap_or_default(),
        )?;
        // Pin the import and edit stamps before accepting a receipt or
        // retrieving passages. Each model dispatch rechecks these same stamps.
        if !question.history.is_empty() {
            session.check_revision(&options)?;
        }
        session.pin_origin(self, paper_id)?;
        let prompt = self.reader_history.contextualize(&session, &question)?;
        let library = self.library.for_workspace(ws, instance);
        let (key, id) = (ws.to_owned(), paper_id.to_owned());
        let topic = question.message.trim().to_owned();
        let selection = !question.selection.is_empty();
        let mut sources = self
            .blocking(move || {
                Ok(
                    library.reader_sources(
                        &key,
                        &id,
                        question.page,
                        &question.selection,
                        &topic,
                    )?,
                )
            })
            .await?;
        self.bound_sources(&mut sources, selection)?;
        if with_cursor {
            let (answer, context) = session.answer(self, &prompt, options, &sources).await?;
            return Ok((answer, Some(context)));
        }
        // Share the in-flight checks, but don't evict another conversation
        // by publishing an unused cursor for a legacy response.
        let answer = self
            .answer_from_sources(ws, instance, &prompt, options, &sources, Some(&session))
            .await?;
        session.ensure_current(self)?;
        Self::record_answer(
            &self.library.for_workspace(ws, instance),
            ws,
            &sources,
            &answer,
        )?;
        self.reader_history
            .remember(&session, &question.message, &answer.text)?;
        Ok((answer, None))
    }
}
