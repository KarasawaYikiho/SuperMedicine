//! The service and a single browser conversation append in publication order.
//! Their FIFO windows must agree so an entire conversation fits in one clear.
use std::collections::VecDeque;

pub const CAPACITY: usize = 128;

pub fn publish<T>(queue: &mut VecDeque<T>, item: T) {
    if queue.len() == CAPACITY {
        queue.pop_front();
    }
    queue.push_back(item);
}
