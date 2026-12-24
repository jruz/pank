pub fn finish<T, E, F>(
    result: Result<T, E>,
    cleanup: Result<(), F>,
    combine: fn(Box<E>, Box<E>) -> E,
) -> Result<T, E>
where
    F: Into<E>,
{
    match (result, cleanup) {
        (outcome, Ok(())) => outcome,
        (Ok(_), Err(error)) => {
            let failure = error.into();
            Err(failure)
        }
        (Err(first), Err(second)) => {
            let original = Box::new(first);
            let error = second.into();
            let later = Box::new(error);
            let both = combine(original, later);
            Err(both)
        }
    }
}
