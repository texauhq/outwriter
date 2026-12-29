-- Persist extracted live cover image URL (og:image / twitter:image) for pre-existing site improvement tasks
ALTER TABLE improvement_tasks ADD COLUMN baseline_image_url TEXT;
