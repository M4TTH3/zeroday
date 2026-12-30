use std::{fmt, future::Future, pin::Pin, task::{Context, Poll}};
pub struct JoinHandle<T>(Option<T>);
#[derive(Debug)] pub struct Failed;
impl fmt::Display for Failed { fn fmt(&self, _: &mut fmt::Formatter) -> fmt::Result { Ok(()) } }
impl std::error::Error for Failed {}
impl<T: Unpin> Future for JoinHandle<T> { type Output = Result<T, Failed>; fn poll(self: Pin<&mut Self>, _: &mut Context) -> Poll<Self::Output> { Poll::Pending } }
pub fn spawn<F: Future + Send + 'static>(_: F) -> JoinHandle<F::Output> where F::Output: Send + 'static { JoinHandle(None) }
pub mod task { pub fn spawn_blocking<T: Send + 'static, F: FnOnce() -> T + Send + 'static>(_: F) -> super::JoinHandle<T> { super::JoinHandle(None) } }
pub mod sync {
    pub mod mpsc {
        use super::super::Failed;
        pub struct Sender<T>(std::marker::PhantomData<T>); pub struct Receiver<T>(std::marker::PhantomData<T>);
        pub fn channel<T>(_: usize) -> (Sender<T>, Receiver<T>) { panic!() }
        impl<T> Sender<T> { pub async fn send(&self, _: T) -> Result<(), Failed> { Ok(()) } }
        impl<T> Receiver<T> { pub async fn recv(&mut self) -> Option<T> { None } }
    }
    pub mod oneshot {
        pub struct Sender<T>(std::marker::PhantomData<T>);
        pub fn channel<T>() -> (Sender<T>, super::super::JoinHandle<T>) { panic!() }
        impl<T> Sender<T> { pub fn send(self, _: T) -> Result<(), T> { Ok(()) } }
    }
}
